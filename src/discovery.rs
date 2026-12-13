use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

const SCAN_WORKERS: usize = 16;
const PROBE_TIMEOUT: Duration = Duration::from_millis(250);

/// True for ADB serials that cannot belong to a physical TV on the LAN:
/// loopback forwards (`127.0.0.1:5555`), AVD serials (`emulator-5554`), and
/// the emulator's internal NAT range (`10.0.2.x`). Auto-discovery must skip
/// these, otherwise it silently drives a local emulator instead of the TV.
#[must_use]
pub fn is_emulator_serial(serial: &str) -> bool {
    let host = serial.split(':').next().unwrap_or(serial);
    host.starts_with("emulator-")
        || host == "localhost"
        || host == "0.0.0.0"
        || host.starts_with("127.")
        || host.starts_with("10.0.2.")
}

/// Returns true for CGNAT (`100.64.0.0/10`), loopback, or link-local addresses.
#[must_use]
pub fn is_non_lan_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    let is_cgnat = a == 100 && (64..=127).contains(&b);
    ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() || is_cgnat
}

#[must_use]
pub fn probe_tcp_port(ip: &str, port: u16, timeout: Duration) -> bool {
    let Ok(addr) = format!("{ip}:{port}").parse::<SocketAddr>() else {
        return false;
    };
    TcpStream::connect_timeout(&addr, timeout).is_ok()
}

#[must_use]
pub fn find_attached_adb_device() -> Option<String> {
    let output = Command::new("adb").args(["devices"]).output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 2 && parts[1] == "device" && parts[0].contains(':') {
            if is_emulator_serial(parts[0]) {
                continue;
            }
            if let Some(ip) = parts[0].split(':').next() {
                return Some(ip.to_string());
            }
        }
    }
    None
}

#[must_use]
pub fn detect_local_subnet_prefix() -> Option<String> {
    if let Some(prefix) = detect_prefix_via_ip_command() {
        return Some(prefix);
    }
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ipv4) if !is_non_lan_ipv4(ipv4) => {
            let oct = ipv4.octets();
            Some(format!("{}.{}.{}.", oct[0], oct[1], oct[2]))
        }
        _ => None,
    }
}

fn detect_prefix_via_ip_command() -> Option<String> {
    let output = Command::new("ip")
        .args(["-4", "-o", "addr", "show", "scope", "global"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    select_lan_prefix(&String::from_utf8_lossy(&output.stdout))
}

fn select_lan_prefix(stdout: &str) -> Option<String> {
    stdout
        .lines()
        .filter_map(parse_lan_prefix_ranked)
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, prefix)| prefix)
}

fn parse_lan_prefix_ranked(line: &str) -> Option<(u8, String)> {
    let mut parts = line.split_whitespace();
    let _index = parts.next()?;
    let iface = parts.next()?.split('@').next().unwrap_or("");
    parts.position(|p| p == "inet")?;
    let (ip_str, _) = parts.next()?.split_once('/')?;
    let ipv4: Ipv4Addr = ip_str.parse().ok()?;
    if is_non_lan_ipv4(ipv4) || is_virtual_iface(iface) {
        return None;
    }
    let rank = u8::from(!ipv4.is_private());
    let [a, b, c, _] = ipv4.octets();
    Some((rank, format!("{a}.{b}.{c}.")))
}

fn is_virtual_iface(iface: &str) -> bool {
    let lower = iface.to_lowercase();
    [
        "tailscale",
        "tun",
        "tap",
        "wg",
        "docker",
        "br-",
        "veth",
        "virbr",
    ]
    .iter()
    .any(|p| lower.starts_with(p))
}

/// Scans the local `/24` LAN subnet using a bounded worker pool.
#[must_use]
pub fn scan_subnet_for_adb(port: u16) -> Option<String> {
    let prefix = detect_local_subnet_prefix()?;
    let targets: Vec<SocketAddr> = (1_u8..=254)
        .filter_map(|i| format!("{prefix}{i}:{port}").parse().ok())
        .collect();
    if targets.is_empty() {
        return None;
    }

    let (tx, rx) = mpsc::channel();
    let chunk_size = targets.len().div_ceil(SCAN_WORKERS);
    thread::scope(|s| {
        for chunk in targets.chunks(chunk_size) {
            let tx = tx.clone();
            s.spawn(move || {
                for addr in chunk {
                    if TcpStream::connect_timeout(addr, PROBE_TIMEOUT).is_ok() {
                        let ip = addr.ip().to_string();
                        if !is_emulator_serial(&ip) {
                            let _ = tx.send(ip);
                            return;
                        }
                    }
                }
            });
        }
    });
    drop(tx);
    rx.recv().ok()
}

/// Path used to persist the last discovered TV IP across restarts.
#[must_use]
pub fn cached_ip_path() -> PathBuf {
    if let Ok(state_home) = std::env::var("XDG_STATE_HOME") {
        if !state_home.is_empty() {
            return Path::new(&state_home).join("terebi/last_tv_ip");
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    Path::new(&home).join(".local/state/terebi/last_tv_ip")
}

#[must_use]
pub fn load_cached_ip(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    let trimmed = raw.trim();
    let parsed: Ipv4Addr = trimmed.parse().ok()?;
    (!is_non_lan_ipv4(parsed) && !is_emulator_serial(trimmed)).then(|| trimmed.to_string())
}

pub fn save_cached_ip(path: &Path, ip: &str) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, format!("{ip}\n"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_select_lan_prefix_skips_tailscale_and_docker() {
        let output = "\
2: tailscale0    inet 100.65.191.86/32 scope global tailscale0
3: docker0       inet 172.17.0.1/16 scope global docker0
4: enp1s0        inet 192.168.1.37/24 brd 192.168.1.255 scope global dynamic enp1s0";
        assert_eq!(select_lan_prefix(output).as_deref(), Some("192.168.1."));
    }

    #[test]
    fn test_select_lan_prefix_returns_none_when_only_tailscale_up() {
        let output = "2: tailscale0    inet 100.65.191.86/32 scope global tailscale0";
        assert_eq!(select_lan_prefix(output), None);
    }

    #[test]
    fn test_cached_ip_roundtrip_filters_invalid() {
        let path = std::env::temp_dir().join(format!("terebi_ip_cache_{}", std::process::id()));
        save_cached_ip(&path, "192.168.1.38");
        assert_eq!(load_cached_ip(&path).as_deref(), Some("192.168.1.38"));
        save_cached_ip(&path, "100.65.191.86");
        assert_eq!(load_cached_ip(&path), None);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_rejects_emulator_serials() {
        for serial in [
            "127.0.0.1:5555",
            "localhost:5555",
            "emulator-5554",
            "10.0.2.2:5555",
            "0.0.0.0:5555",
        ] {
            assert!(is_emulator_serial(serial), "{serial} should be rejected");
        }
    }

    #[test]
    fn test_accepts_lan_tv_serials() {
        for serial in ["192.168.1.38:5555", "10.1.2.3:5555", "172.16.0.9:5555"] {
            assert!(!is_emulator_serial(serial), "{serial} should be accepted");
        }
    }
}
