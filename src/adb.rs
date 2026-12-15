use anyhow::{Context, Result};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::discovery;

mod resolve;
mod runner;

use resolve::{has_explicit_ip, parse_device_state, resolve_with_scan, DiscoveryState};
use runner::run_captured;

/// Upper bound for any single ADB round trip. A TV that drops off the network
/// leaves `adb` blocked forever; without this the bot's single-threaded loop
/// would stop answering Telegram as well.
const ADB_TIMEOUT: Duration = Duration::from_secs(20);

/// Upper bound for `adb connect` handshakes so dead hosts do not stall the bot.
const ADB_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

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
            state: Arc::new(Mutex::new(DiscoveryState::new(initial_cached))),
        }
    }

    pub fn resolve_target(&self) -> Result<String> {
        let mut lock = self
            .state
            .lock()
            .map_err(|e| anyhow::anyhow!("Lock poisoned: {e}"))?;
        let devices_out = Self::adb_devices_output();
        resolve_with_scan(&self.ip, self.port, &mut lock, devices_out.as_deref())
    }

    fn clear_active_if_matches(&self, target: &str) {
        let Some((ip, _)) = target.split_once(':') else {
            return;
        };
        if let Ok(mut lock) = self.state.lock() {
            if lock.active_ip.as_deref() == Some(ip) {
                lock.active_ip = None;
            }
            if lock.cached_ip.as_deref() == Some(ip) {
                lock.cached_ip = None;
            }
        }
    }

    #[must_use]
    pub fn target(&self) -> String {
        if let Ok(lock) = self.state.lock() {
            if let Some(ref active) = lock.active_ip {
                return format!("{active}:{}", self.port);
            }
            if !has_explicit_ip(&self.ip) {
                if let Some(ref cached) = lock.cached_ip {
                    return format!("{cached}:{}", self.port);
                }
            }
        }
        format!("{}:{}", self.ip, self.port)
    }

    fn adb_devices_output() -> Option<String> {
        let output = Command::new("adb").args(["devices"]).output().ok()?;
        Some(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn is_target_connected(target: &str) -> bool {
        Self::device_state(target).as_deref() == Some("device")
    }

    /// State ADB reports for `target` (`device`, `offline`, `unauthorized`, ...).
    fn device_state(target: &str) -> Option<String> {
        let devices = Self::adb_devices_output()?;
        parse_device_state(&devices, target)
    }

    pub fn connect(&self) -> Result<bool> {
        let target = self.resolve_target()?;
        Self::connect_target(&target)
    }

    fn connect_target(target: &str) -> Result<bool> {
        // `adb connect` keeps an existing transport that is in a broken state,
        // so a device stuck in `offline`/`authorizing` never recovers. The
        // transport has to be torn down first.
        if Self::device_state(target).is_some_and(|state| state != "device") {
            let mut disconnect = Command::new("adb");
            disconnect.args(["disconnect", target]);
            let _ = run_captured(&mut disconnect, ADB_CONNECT_TIMEOUT);
        }

        let mut command = Command::new("adb");
        command.args(["connect", target]);
        let output = run_captured(&mut command, ADB_CONNECT_TIMEOUT)
            .with_context(|| format!("Failed to run adb connect {target}"))?;

        let text = String::from_utf8_lossy(&output);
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
            let connected = Self::connect_target(&target)?;
            if !connected {
                self.clear_active_if_matches(&target);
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

/// True when an ADB error means the device hung up mid-command, which is the
/// expected outcome of a reboot request rather than a failure.
fn is_transport_drop(err: &anyhow::Error) -> bool {
    let message = err.to_string().to_lowercase();
    ["closed", "offline", "reset", "broken pipe"]
        .iter()
        .any(|needle| message.contains(needle))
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
}
