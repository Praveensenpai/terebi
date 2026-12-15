use anyhow::Result;
use std::time::{Duration, Instant};

use crate::discovery;

/// Minimum gap between full `/24` LAN scans when the TV is offline.
const SUBNET_SCAN_COOLDOWN: Duration = Duration::from_secs(300);

/// Timeout for probing a configured or cached TV IP directly before scanning.
const CACHED_PROBE_TIMEOUT: Duration = Duration::from_millis(250);

#[derive(Debug, Default)]
pub(super) struct DiscoveryState {
    pub(super) active_ip: Option<String>,
    pub(super) cached_ip: Option<String>,
    pub(super) last_scan_at: Option<Instant>,
}

impl DiscoveryState {
    pub(super) fn new(initial_cached: Option<String>) -> Self {
        Self {
            active_ip: None,
            cached_ip: initial_cached,
            last_scan_at: None,
        }
    }
}

pub(super) fn has_explicit_ip(ip: &str) -> bool {
    ip != "auto" && !ip.is_empty()
}

pub(super) fn ordered_candidate_ips(ip: &str, state: &DiscoveryState) -> Vec<String> {
    let mut out = Vec::new();
    for candidate in [
        state.active_ip.as_deref(),
        has_explicit_ip(ip).then_some(ip),
        state.cached_ip.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if !out.iter().any(|seen: &String| seen == candidate) {
            out.push(candidate.to_string());
        }
    }
    out
}

pub(super) fn record_discovered(state: &mut DiscoveryState, ip: &str, port: u16) -> String {
    if state.cached_ip.as_deref() != Some(ip) {
        discovery::save_cached_ip(&discovery::cached_ip_path(), ip);
        state.cached_ip = Some(ip.to_string());
    }
    state.active_ip = Some(ip.to_string());
    format!("{ip}:{port}")
}

pub(super) fn find_reachable_candidate(
    ip: &str,
    port: u16,
    state: &mut DiscoveryState,
    devices_output: Option<&str>,
) -> Option<String> {
    let candidates = ordered_candidate_ips(ip, state);
    if let Some(devices_out) = devices_output {
        for candidate in &candidates {
            let target = format!("{candidate}:{port}");
            if parse_device_state(devices_out, &target).as_deref() == Some("device") {
                state.active_ip = Some(candidate.clone());
                return Some(target);
            }
        }
    }

    for candidate in &candidates {
        if discovery::probe_tcp_port(candidate, port, CACHED_PROBE_TIMEOUT) {
            state.active_ip = Some(candidate.clone());
            return Some(format!("{candidate}:{port}"));
        }
    }

    discovery::find_attached_adb_device(port)
        .map(|attached| record_discovered(state, &attached, port))
}

pub(super) fn resolve_with_scan(
    ip: &str,
    port: u16,
    state: &mut DiscoveryState,
    devices_output: Option<&str>,
) -> Result<String> {
    if let Some(target) = find_reachable_candidate(ip, port, state, devices_output) {
        return Ok(target);
    }

    let prev_ip = select_previous_ip_hint(
        state.active_ip.as_deref(),
        state.cached_ip.as_deref(),
        has_explicit_ip(ip).then_some(ip),
    );

    if let Some(discovered) = discovery::scan_nearby_for_adb(port, prev_ip.as_deref()) {
        return Ok(record_discovered(state, &discovered, port));
    }

    if !should_scan_now(state.last_scan_at, Instant::now(), SUBNET_SCAN_COOLDOWN) {
        anyhow::bail!("{}", offline_message(ip, port, true));
    }

    state.last_scan_at = Some(Instant::now());
    if let Some(discovered) = discovery::scan_subnet_for_adb_near(port, prev_ip.as_deref()) {
        return Ok(record_discovered(state, &discovered, port));
    }

    anyhow::bail!("{}", offline_message(ip, port, false));
}

pub(super) fn select_previous_ip_hint(
    active: Option<&str>,
    cached: Option<&str>,
    configured: Option<&str>,
) -> Option<String> {
    active.or(cached).or(configured).map(str::to_string)
}

pub(super) fn offline_message(ip: &str, port: u16, during_cooldown: bool) -> String {
    if has_explicit_ip(ip) {
        if during_cooldown {
            return format!(
                "Could not connect to TV at {ip}:{port} (offline; skipping /24 scan during cooldown)"
            );
        }
        return format!(
            "Could not connect to TV at {ip}:{port} (auto-discovery found no TV on local network)"
        );
    }
    if during_cooldown {
        "TV offline; skipping /24 subnet scan during cooldown.".to_string()
    } else {
        "Failed to auto-discover TV on local network. Ensure ADB network debugging is enabled."
            .to_string()
    }
}

/// Returns true if no scan has run yet or the cooldown window has elapsed.
pub(super) fn should_scan_now(
    last_scan: Option<Instant>,
    now: Instant,
    cooldown: Duration,
) -> bool {
    last_scan.is_none_or(|prev| now.saturating_duration_since(prev) >= cooldown)
}

/// Extract the state ADB lists for `target`, skipping the header line.
pub(super) fn parse_device_state(devices_output: &str, target: &str) -> Option<String> {
    for line in devices_output.lines().skip(1) {
        let mut parts = line.split_whitespace();
        if parts.next() == Some(target) {
            return parts.next().map(str::to_string);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_explicit_ip_detection() {
        assert!(has_explicit_ip("192.168.1.38"));
        assert!(!has_explicit_ip("auto"));
        assert!(!has_explicit_ip(""));
    }

    #[test]
    fn test_previous_ip_hint_priority() {
        assert_eq!(
            select_previous_ip_hint(
                Some("192.168.1.43"),
                Some("192.168.1.40"),
                Some("192.168.1.38")
            )
            .as_deref(),
            Some("192.168.1.43")
        );
        assert_eq!(
            select_previous_ip_hint(None, Some("192.168.1.40"), Some("192.168.1.38")).as_deref(),
            Some("192.168.1.40")
        );
        assert_eq!(
            select_previous_ip_hint(None, None, Some("192.168.1.38")).as_deref(),
            Some("192.168.1.38")
        );
    }

    #[test]
    fn test_ordered_candidate_ips_dedupes() {
        let state = DiscoveryState {
            active_ip: Some("192.168.1.43".to_string()),
            cached_ip: Some("192.168.1.43".to_string()),
            last_scan_at: None,
        };
        assert_eq!(
            ordered_candidate_ips("192.168.1.38", &state),
            vec!["192.168.1.43", "192.168.1.38"]
        );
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
