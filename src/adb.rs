use anyhow::{Context, Result};
use std::fs::{self, File};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::discovery;

/// Upper bound for any single ADB round trip. A TV that drops off the network
/// leaves `adb` blocked forever; without this the bot's single-threaded loop
/// would stop answering Telegram as well.
const ADB_TIMEOUT: Duration = Duration::from_secs(20);

/// Poll interval while waiting for an ADB child to finish.
const POLL_INTERVAL: Duration = Duration::from_millis(25);

/// Minimum gap between full `/24` LAN scans when the TV is offline.
const SUBNET_SCAN_COOLDOWN: Duration = Duration::from_secs(300);

/// Timeout for probing a previously cached TV IP directly before scanning.
const CACHED_PROBE_TIMEOUT: Duration = Duration::from_millis(400);

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Default)]
struct DiscoveryState {
    cached_ip: Option<String>,
    last_scan_at: Option<Instant>,
}

#[derive(Debug, Clone)]
pub struct AdbDevice {
    pub ip: String,
    pub port: u16,
    state: Arc<Mutex<DiscoveryState>>,
}

impl AdbDevice {
    #[must_use]
    pub fn new(ip: String, port: u16) -> Self {
        let initial_cached = discovery::load_cached_ip(&discovery::cached_ip_path());
        Self {
            ip,
            port,
            state: Arc::new(Mutex::new(DiscoveryState {
                cached_ip: initial_cached,
                last_scan_at: None,
            })),
        }
    }

    pub fn resolve_target(&self) -> Result<String> {
        if self.ip != "auto" && !self.ip.is_empty() {
            return Ok(format!("{}:{}", self.ip, self.port));
        }

        let mut lock = self
            .state
            .lock()
            .map_err(|e| anyhow::anyhow!("Lock poisoned: {e}"))?;

        if let Some(attached) = discovery::find_attached_adb_device() {
            let target = format!("{attached}:{}", self.port);
            if lock.cached_ip.as_deref() != Some(&attached) {
                discovery::save_cached_ip(&discovery::cached_ip_path(), &attached);
                lock.cached_ip = Some(attached);
            }
            return Ok(target);
        }

        if let Some(ref cached_ip) = lock.cached_ip {
            let candidate = format!("{cached_ip}:{}", self.port);
            if Self::is_target_connected(&candidate)
                || discovery::probe_tcp_port(cached_ip, self.port, CACHED_PROBE_TIMEOUT)
            {
                return Ok(candidate);
            }
        }

        if !should_scan_now(lock.last_scan_at, Instant::now(), SUBNET_SCAN_COOLDOWN) {
            anyhow::bail!("TV offline; skipping /24 subnet scan during cooldown.");
        }

        lock.last_scan_at = Some(Instant::now());
        if let Some(discovered) = discovery::scan_subnet_for_adb(self.port) {
            let target = format!("{discovered}:{}", self.port);
            discovery::save_cached_ip(&discovery::cached_ip_path(), &discovered);
            lock.cached_ip = Some(discovered);
            return Ok(target);
        }

        anyhow::bail!(
            "Failed to auto-discover TV on local network. Ensure ADB network debugging is enabled."
        );
    }

    #[must_use]
    pub fn target(&self) -> String {
        self.resolve_target()
            .unwrap_or_else(|_| format!("{}:{}", self.ip, self.port))
    }

    fn is_target_connected(target: &str) -> bool {
        Self::device_state(target).as_deref() == Some("device")
    }

    /// State ADB reports for `target` (`device`, `offline`, `unauthorized`, ...).
    fn device_state(target: &str) -> Option<String> {
        let output = Command::new("adb").args(["devices"]).output().ok()?;
        parse_device_state(&String::from_utf8_lossy(&output.stdout), target)
    }

    pub fn connect(&self) -> Result<bool> {
        let target = self.resolve_target()?;

        // `adb connect` keeps an existing transport that is in a broken state,
        // so a device stuck in `offline`/`authorizing` never recovers. The
        // transport has to be torn down first.
        if Self::device_state(&target).is_some_and(|state| state != "device") {
            let _ = Command::new("adb").args(["disconnect", &target]).output();
        }

        let output = Command::new("adb")
            .args(["connect", &target])
            .output()
            .with_context(|| format!("Failed to run adb connect {target}"))?;

        let text = String::from_utf8_lossy(&output.stdout);
        Ok(text.contains("connected to") || text.contains("already connected"))
    }

    #[must_use]
    pub fn is_connected(&self) -> bool {
        let Ok(target) = self.resolve_target() else {
            return false;
        };
        Self::is_target_connected(&target)
    }

    pub fn ensure_connected(&self) -> Result<()> {
        let _ = self.ensure_connected_target()?;
        Ok(())
    }

    fn ensure_connected_target(&self) -> Result<String> {
        let target = self.resolve_target()?;
        if !Self::is_target_connected(&target) {
            let connected = self.connect()?;
            if !connected {
                anyhow::bail!("Could not connect to TV at {target}");
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        Ok(target)
    }

    pub fn shell(&self, args: &[&str]) -> Result<String> {
        let target = self.ensure_connected_target()?;
        let mut cmd = vec!["-s", &target, "shell"];
        cmd.extend_from_slice(args);

        let mut command = Command::new("adb");
        command.args(&cmd);
        let output = run_captured(&mut command, ADB_TIMEOUT)
            .with_context(|| format!("adb shell failed on {target}"))?;

        Ok(String::from_utf8_lossy(&output).to_string())
    }

    /// Ask the device to reboot; `power_off` shuts it down instead.
    ///
    /// ADB normally closes the transport while the device restarts, so a
    /// disconnect reported after the request is treated as success.
    pub fn reboot(&self, power_off: bool) -> Result<()> {
        let target = self.ensure_connected_target()?;
        let mut args = vec!["-s", target.as_str(), "reboot"];
        if power_off {
            args.push("-p");
        }

        let mut command = Command::new("adb");
        command.args(&args);
        run_captured(&mut command, ADB_TIMEOUT)
            .map(|_| ())
            .or_else(|err| {
                if is_transport_drop(&err) {
                    Ok(())
                } else {
                    Err(err)
                }
            })
    }

    pub fn exec_raw(&self, args: &[&str]) -> Result<Vec<u8>> {
        let target = self.ensure_connected_target()?;
        let mut cmd = vec!["-s", &target, "exec-out"];
        cmd.extend_from_slice(args);

        let mut command = Command::new("adb");
        command.args(&cmd);
        run_captured(&mut command, ADB_TIMEOUT)
            .with_context(|| format!("adb exec-out failed on {target}"))
    }
}

/// Returns true if no scan has run yet or the cooldown window has elapsed.
fn should_scan_now(last_scan: Option<Instant>, now: Instant, cooldown: Duration) -> bool {
    last_scan.is_none_or(|prev| now.saturating_duration_since(prev) >= cooldown)
}

/// Extract the state ADB lists for `target`, skipping the header line.
fn parse_device_state(devices_output: &str, target: &str) -> Option<String> {
    for line in devices_output.lines().skip(1) {
        let mut parts = line.split_whitespace();
        if parts.next() == Some(target) {
            return parts.next().map(str::to_string);
        }
    }
    None
}

/// True when an ADB error means the device hung up mid-command, which is the
/// expected outcome of a reboot request rather than a failure.
fn is_transport_drop(err: &anyhow::Error) -> bool {
    let message = err.to_string().to_lowercase();
    ["closed", "offline", "reset", "broken pipe"]
        .iter()
        .any(|needle| message.contains(needle))
}

/// Run a command with stdout/stderr captured to temp files and a hard deadline.
///
/// Files are used instead of pipes so a large payload (`screencap` is several
/// megabytes) can never block on a full pipe while the deadline is polled.
fn run_captured(command: &mut Command, timeout: Duration) -> Result<Vec<u8>> {
    let base = std::env::temp_dir().join(format!(
        "terebi-adb-{}-{}",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let out_path = base.with_extension("out");
    let err_path = base.with_extension("err");

    let out_file = File::create(&out_path)
        .with_context(|| format!("Failed to create {}", out_path.display()))?;
    let err_file = File::create(&err_path)
        .with_context(|| format!("Failed to create {}", err_path.display()))?;

    command
        .stdin(Stdio::null())
        .stdout(Stdio::from(out_file))
        .stderr(Stdio::from(err_file));

    let result = spawn_and_wait(command, timeout, &out_path, &err_path);
    let _ = fs::remove_file(&out_path);
    let _ = fs::remove_file(&err_path);
    result
}

fn spawn_and_wait(
    command: &mut Command,
    timeout: Duration,
    out_path: &std::path::Path,
    err_path: &std::path::Path,
) -> Result<Vec<u8>> {
    let mut child = command.spawn().context("Failed to spawn adb")?;
    let deadline = Instant::now() + timeout;

    loop {
        if let Some(status) = child.try_wait().context("Failed to poll adb")? {
            let stdout = fs::read(out_path).unwrap_or_default();
            if status.success() {
                return Ok(stdout);
            }
            let stderr = fs::read_to_string(err_path).unwrap_or_default();
            anyhow::bail!("adb exited with {status}: {}", stderr.trim());
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("adb command timed out after {}s", timeout.as_secs());
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_adb_target_string() {
        let dev = AdbDevice::new("192.168.1.100".to_string(), 5555);
        assert_eq!(dev.target(), "192.168.1.100:5555");
    }

    #[test]
    fn test_parse_device_state_reads_reported_state() {
        let output = concat!(
            "List of devices attached\n",
            "192.168.1.38:5555\toffline\n",
            "emulator-5554\tdevice\n",
            "\n"
        );
        assert_eq!(
            parse_device_state(output, "192.168.1.38:5555").as_deref(),
            Some("offline")
        );
        assert_eq!(
            parse_device_state(output, "emulator-5554").as_deref(),
            Some("device")
        );
        assert_eq!(parse_device_state(output, "10.0.0.2:5555"), None);
    }

    #[test]
    fn test_is_transport_drop_matches_disconnects() {
        for message in [
            "adb exited with exit status: 1: error: closed",
            "adb exited with exit status: 1: error: device offline",
            "adb exited with exit status: 1: Connection reset by peer",
        ] {
            assert!(is_transport_drop(&anyhow::anyhow!(message.to_string())));
        }
        let genuine = anyhow::anyhow!("adb exited with exit status: 1: error: no devices found");
        assert!(!is_transport_drop(&genuine));
    }

    #[test]
    fn test_run_captured_returns_stdout() -> Result<()> {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "printf hello"]);
        assert_eq!(run_captured(&mut cmd, Duration::from_secs(5))?, b"hello");
        Ok(())
    }

    #[test]
    fn test_run_captured_reports_failure() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "echo boom >&2; exit 3"]);
        let err = run_captured(&mut cmd, Duration::from_secs(5));
        let message = err.map_or_else(|e| e.to_string(), |_| String::new());
        assert!(message.contains("boom"), "unexpected message: {message}");
    }

    #[test]
    fn test_run_captured_enforces_timeout() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "sleep 5"]);
        let started = Instant::now();
        let err = run_captured(&mut cmd, Duration::from_millis(200));
        assert!(err.is_err());
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "timeout was not enforced"
        );
    }

    #[test]
    fn test_should_scan_now_enforces_cooldown() {
        let t0 = Instant::now();
        let cooldown = Duration::from_secs(300);
        assert!(should_scan_now(None, t0, cooldown));
        assert!(!should_scan_now(
            Some(t0),
            t0 + Duration::from_secs(10),
            cooldown
        ));
        assert!(should_scan_now(Some(t0), t0 + cooldown, cooldown));
    }
}
