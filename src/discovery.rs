use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

const SCAN_WORKERS: usize = 16;
const PROBE_TIMEOUT: Duration = Duration::from_millis(250);
const NEARBY_PROBE_LIMIT: usize = 32;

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
pub fn find_attached_adb_device(port: u16) -> Option<String> {
    let output = Command::new("adb").args(["devices"]).output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let port_str = port.to_string();
    for line in text.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 2 || parts[1] != "device" || is_emulator_serial(parts[0]) {
            continue;
        }
        let Some((ip, p)) = parts[0].split_once(':') else {
            continue;
        };
        if p == port_str {
            return Some(ip.to_string());
        }
    }
    None
}

#[must_use]
pub fn detect_local_lan_ip() -> Option<Ipv4Addr> {
    if let Some(ip) = detect_lan_ip_via_ip_command() {
        return Some(ip);
    }
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ipv4) if !is_non_lan_ipv4(ipv4) => Some(ipv4),
        _ => None,
    }
}

fn detect_lan_ip_via_ip_command() -> Option<Ipv4Addr> {
    let output = Command::new("ip")
        .args(["-4", "-o", "addr", "show", "scope", "global"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    select_lan_ip(&String::from_utf8_lossy(&output.stdout))
}

fn select_lan_ip(stdout: &str) -> Option<Ipv4Addr> {
    stdout
        .lines()
        .filter_map(parse_lan_ip_ranked)
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, ip)| ip)
}

fn parse_lan_ip_ranked(line: &str) -> Option<(u8, Ipv4Addr)> {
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
    Some((rank, ipv4))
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

/// Orders host octets `1..=254` outward from `center` (`c-1, c+1, c-2, c+2, ...`).
#[must_use]
pub fn ordered_host_octets(center: Option<u8>) -> Vec<u8> {
    let Some(origin) = center.filter(|&o| (1..=254).contains(&o)) else {
        return (1_u8..=254).collect();
    };
    let mut octets = Vec::with_capacity(253);
    for delta in 1_u8..=254 {
        let low = origin.checked_sub(delta).filter(|&o| o >= 1);
        let high = origin.checked_add(delta).filter(|&o| o <= 254);
        if low.is_none() && high.is_none() {
            break;
        }
        if let Some(o) = low {
            octets.push(o);
        }
        if let Some(o) = high {
            octets.push(o);
        }
    }
    octets
}

fn last_octet_for_prefix(ip_str: &str, prefix: &str) -> Option<u8> {
    let ipv4: Ipv4Addr = ip_str.parse().ok()?;
    let [a, b, c, d] = ipv4.octets();
    (format!("{a}.{b}.{c}.") == prefix).then_some(d)
}

fn build_outward_targets(port: u16, prev_ip: Option<&str>) -> Vec<SocketAddr> {
    let Some(local_ip) = detect_local_lan_ip() else {
        return Vec::new();
    };
    let [a, b, c, local_octet] = local_ip.octets();
    let prefix = format!("{a}.{b}.{c}.");
    let origin = prev_ip
        .and_then(|ip| last_octet_for_prefix(ip, &prefix))
        .or(Some(local_octet));

    ordered_host_octets(origin)
        .into_iter()
        .filter(|&o| o != local_octet)
        .filter_map(|o| format!("{prefix}{o}:{port}").parse().ok())
        .collect()
}

fn probe_worker(
    targets: &[SocketAddr],
    next_idx: &AtomicUsize,
    found: &AtomicBool,
    tx: &mpsc::Sender<String>,
) {
    while !found.load(Ordering::Relaxed) {
        let idx = next_idx.fetch_add(1, Ordering::Relaxed);
        let Some(addr) = targets.get(idx) else {
            return;
        };
        if TcpStream::connect_timeout(addr, PROBE_TIMEOUT).is_err() {
            continue;
        }
        let ip = addr.ip().to_string();
        if !is_emulator_serial(&ip) {
            found.store(true, Ordering::Relaxed);
            let _ = tx.send(ip);
            return;
        }
    }
}

fn scan_targets_parallel(targets: &[SocketAddr]) -> Option<String> {
    if targets.is_empty() {
        return None;
    }
    let next_idx = AtomicUsize::new(0);
    let found = AtomicBool::new(false);
    let (tx, rx) = mpsc::channel();
    let workers = SCAN_WORKERS.min(targets.len());

    thread::scope(|s| {
        for _ in 0..workers {
            let tx = tx.clone();
            let next_idx = &next_idx;
            let found = &found;
            s.spawn(move || probe_worker(targets, next_idx, found, &tx));
        }
    });
    drop(tx);
    rx.recv().ok()
}

/// Probes the closest `±16` neighbors around `prev_ip` in parallel.
#[must_use]
pub fn scan_nearby_for_adb(port: u16, prev_ip: Option<&str>) -> Option<String> {
    let targets = build_outward_targets(port, prev_ip);
    let limit = targets.len().min(NEARBY_PROBE_LIMIT);
    scan_targets_parallel(&targets[..limit])
}

/// Scans the local `/24` LAN subnet outward from `prev_ip` (or the host IP).
#[must_use]
pub fn scan_subnet_for_adb_near(port: u16, prev_ip: Option<&str>) -> Option<String> {
    let targets = build_outward_targets(port, prev_ip);
    scan_targets_parallel(&targets)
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
    fn test_select_lan_ip_skips_tailscale_and_docker() {
        let output = "\
2: tailscale0    inet 100.65.191.86/32 scope global tailscale0
3: docker0       inet 172.17.0.1/16 scope global docker0
4: enp1s0        inet 192.168.1.37/24 brd 192.168.1.255 scope global dynamic enp1s0";
        assert_eq!(select_lan_ip(output), Some(Ipv4Addr::new(192, 168, 1, 37)));
    }

    #[test]
    fn test_select_lan_ip_returns_none_when_only_tailscale_up() {
        let output = "2: tailscale0    inet 100.65.191.86/32 scope global tailscale0";
        assert_eq!(select_lan_ip(output), None);
    }

    #[test]
    fn test_ordered_host_octets_outward_from_38() {
        let octets = ordered_host_octets(Some(38));
        assert_eq!(&octets[..10], &[37, 39, 36, 40, 35, 41, 34, 42, 33, 43]);
        assert_eq!(octets.len(), 253);
        assert!(!octets.contains(&38));
        assert_eq!(octets.last().copied(), Some(254));
    }

    #[test]
    fn test_ordered_host_octets_handles_edges() {
        let low = ordered_host_octets(Some(1));
        assert_eq!(&low[..3], &[2, 3, 4]);
        assert_eq!(low.len(), 253);

        let high = ordered_host_octets(Some(254));
        assert_eq!(&high[..3], &[253, 252, 251]);
        assert_eq!(high.len(), 253);

        let fallback = ordered_host_octets(None);
        assert_eq!(fallback.len(), 254);
        assert_eq!(fallback[0], 1);
        assert_eq!(fallback[253], 254);
    }

    #[test]
    fn test_last_octet_for_prefix_checks_subnet() {
        assert_eq!(
            last_octet_for_prefix("192.168.1.38", "192.168.1."),
            Some(38)
        );
        assert_eq!(last_octet_for_prefix("10.0.0.5", "192.168.1."), None);
        assert_eq!(last_octet_for_prefix("auto", "192.168.1."), None);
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
