//! Hosts that anti-adblock scripts report to (`data/anti_adblock_beacons.txt`). A request to one is
//! a hint for the breakage detector; it changes no blocking decision.

const BEACONS: &str = include_str!("../data/anti_adblock_beacons.txt");

/// The listed beacon domains, in file order.
pub fn beacon_hosts() -> impl Iterator<Item = &'static str> {
    BEACONS.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'))
}

/// Whether `host` is a listed beacon domain or a subdomain of one (case and a trailing dot ignored).
pub fn is_anti_adblock_beacon(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    beacon_hosts().any(|b| host == b || host.strip_suffix(b).is_some_and(|rest| rest.ends_with('.')))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_starts_with_error_report_com() {
        assert_eq!(beacon_hosts().next(), Some("error-report.com"));
    }

    #[test]
    fn a_beacon_host_matches_itself_and_its_subdomains_only() {
        assert!(is_anti_adblock_beacon("error-report.com"));
        assert!(is_anti_adblock_beacon("a.b.Error-Report.COM."));
        assert!(!is_anti_adblock_beacon("not-error-report.com"));
        assert!(!is_anti_adblock_beacon("error-report.com.example"));
        assert!(!is_anti_adblock_beacon("example.com"));
    }
}
