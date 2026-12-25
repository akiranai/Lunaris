//! Network byte totals since boot.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NetCounters {
    pub rx: u64,
    pub tx: u64,
}

/// The counters of every interface but loopback, and which of them make up the totals.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetReading {
    ifaces: BTreeMap<String, NetCounters>,
    counted: BTreeSet<String>,
}

impl NetReading {
    /// What the counted interfaces moved since `before`. Interface by interface, so one that has just come adds
    /// nothing for its past, and one that left (or started again from zero) takes nothing away.
    pub fn moved_since(&self, before: &NetReading) -> NetCounters {
        let mut n = NetCounters::default();
        for name in &self.counted {
            if let (Some(a), Some(b)) = (before.ifaces.get(name), self.ifaces.get(name)) {
                n.rx += b.rx.saturating_sub(a.rx);
                n.tx += b.tx.saturating_sub(a.tx);
            }
        }
        n
    }
}

/// The interfaces that hold a default route (IPv4 or IPv6).
fn default_routes(root: &Path) -> BTreeSet<String> {
    let read = |f: &str| fs::read_to_string(root.join(f)).unwrap_or_default();
    let mut out = BTreeSet::new();
    for l in read("proc/net/route").lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.len() > 7 && f[1] == "00000000" && f[7] == "00000000" {
            out.insert(f[0].to_string());
        }
    }
    for l in read("proc/net/ipv6_route").lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.len() == 10 && f[1] == "00" && f[0].bytes().all(|b| b == b'0') {
            out.insert(f[9].to_string());
        }
    }
    out
}

/// Whether anything leads out of this PC right now.
pub fn has_default_route(root: &Path) -> bool {
    !default_routes(root).is_empty()
}

/// The ppp interfaces that hold a default route and carry it over no real adapter, as a modem does. PPPoE runs over
/// a card (the kernel lists it), and a VPN over ppp needs a card that still leads out through a gateway: both are
/// counted there already.
fn modems(root: &Path, real: &BTreeSet<String>) -> Vec<String> {
    let read = |f: &str| fs::read_to_string(root.join(f)).unwrap_or_default();
    let pppoe = read("proc/net/pppoe").lines().skip(1).any(|l| !l.trim().is_empty());
    let leads_out = read("proc/net/route").lines().any(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        f.len() > 3 && real.contains(f[0]) && u16::from_str_radix(f[3], 16).is_ok_and(|flags| flags & 2 != 0)
    });
    if pppoe || leads_out {
        return Vec::new();
    }
    default_routes(root).into_iter().filter(|n| n.starts_with("ppp")).collect()
}

/// Traffic through a VPN, a container network or a bridge passes a real adapter too, so only real adapters (those
/// with a `device` link) are counted. Where there is none: the interfaces with a default route, else all of them.
pub fn read_net(root: &Path) -> NetReading {
    let text = fs::read_to_string(root.join("proc/net/dev")).unwrap_or_default();
    let mut ifaces = BTreeMap::new();
    for line in text.lines() {
        let Some((iface, rest)) = line.split_once(':') else { continue };
        let iface = iface.trim();
        if iface == "lo" {
            continue;
        }
        let f: Vec<&str> = rest.split_whitespace().collect();
        if f.len() < 9 {
            continue;
        }
        ifaces.insert(iface.to_string(), NetCounters { rx: f[0].parse().unwrap_or(0), tx: f[8].parse().unwrap_or(0) });
    }
    let mut counted: BTreeSet<String> = ifaces.keys().filter(|n| root.join("sys/class/net").join(n).join("device").exists()).cloned().collect();
    if !counted.is_empty() {
        let extra = modems(root, &counted);
        counted.extend(extra.into_iter().filter(|n| ifaces.contains_key(n)));
    }
    if counted.is_empty() {
        counted = default_routes(root).into_iter().filter(|n| ifaces.contains_key(n)).collect();
    }
    if counted.is_empty() {
        counted = ifaces.keys().cloned().collect();
    }
    NetReading { ifaces, counted }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::testutil::*;

    const HEAD: &str = "Inter-|\n face |\n";

    fn dev(root: &Path, rows: &[(&str, u64, u64)]) {
        let body: String = rows.iter().map(|(n, rx, tx)| format!("{n}: {rx} 1 0 0 0 0 0 0 {tx} 1 0 0 0 0 0 0\n")).collect();
        put(root, "proc/net/dev", &format!("{HEAD}{body}"));
    }

    fn total(r: &NetReading) -> (u64, u64) {
        let zero = NetReading { ifaces: r.ifaces.keys().map(|k| (k.clone(), NetCounters::default())).collect(), counted: BTreeSet::new() };
        let n = r.moved_since(&zero);
        (n.rx, n.tx)
    }

    #[test]
    fn without_anything_to_tell_them_apart_everything_but_loopback_counts() {
        assert_eq!(total(&read_net(&fixture("sysroot-desktop"))), (1980004210, 80879676));
        assert_eq!(read_net(&fixture("sysroot-minimal")), NetReading::default());
        assert_eq!(read_net(tempfile::tempdir().unwrap().path()), NetReading::default());
    }

    #[test]
    fn only_real_adapters_count_so_tunnels_and_bridges_are_not_counted_twice() {
        let t = tempfile::tempdir().unwrap();
        for real in ["eno1", "wlan0"] {
            put(t.path(), &format!("sys/class/net/{real}/device/uevent"), "");
        }
        put(t.path(), "sys/class/net/docker0/mtu", "1500");
        dev(t.path(), &[("lo", 9, 9), ("eno1", 100, 10), ("wlan0", 20, 2), ("docker0", 500, 50), ("wg0", 70, 7)]);
        assert_eq!(total(&read_net(t.path())), (120, 12));
    }

    #[test]
    fn with_no_real_adapter_the_default_route_decides() {
        let t = tempfile::tempdir().unwrap();
        dev(t.path(), &[("eth0", 100, 10), ("veth1", 500, 50), ("tun6", 30, 3)]);
        put(t.path(), "proc/net/route", "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\neth0\t00000000\t0100A8C0\t0003\t0\t0\t0\t00000000\neth0\t0000A8C0\t00000000\t0001\t0\t0\t0\t00FFFFFF\n");
        let z = "0".repeat(32);
        put(t.path(), "proc/net/ipv6_route", &format!("{z} 00 {z} 00 {z} 00000400 00000001 00000000 00000003 tun6\n{z} 00 {z} 00 {z} ffffffff 00000001 00000000 00200200 lo\n"));
        assert_eq!(total(&read_net(t.path())), (130, 13));
    }

    #[test]
    fn a_modem_over_ppp_counts_beside_an_idle_card_and_pppoe_and_vpns_count_once() {
        let t = tempfile::tempdir().unwrap();
        put(t.path(), "sys/class/net/eno1/device/uevent", "");
        dev(t.path(), &[("eno1", 0, 0), ("ppp0", 500, 50)]);
        let head = "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\n";
        let ppp = "ppp0\t00000000\t00000000\t0001\t0\t0\t0\t00000000\n";
        put(t.path(), "proc/net/route", &format!("{head}{ppp}"));
        assert_eq!(total(&read_net(t.path())), (500, 50), "a modem");
        // PPPoE runs over the card, which counts it already.
        put(t.path(), "proc/net/pppoe", "Id       Address              Device\n00000001 02:00:00:00:00:01     eno1\n");
        assert_eq!(total(&read_net(t.path())), (0, 0));
        // A VPN over ppp: the card still leads out through its gateway.
        put(t.path(), "proc/net/pppoe", "Id       Address              Device\n");
        put(t.path(), "proc/net/route", &format!("{head}{ppp}eno1\t010200C0\t0100A8C0\t0007\t0\t0\t0\tFFFFFFFF\n"));
        assert_eq!(total(&read_net(t.path())), (0, 0));
    }

    #[test]
    fn an_adapter_that_comes_or_goes_neither_adds_its_past_nor_takes_the_total_down() {
        let t = tempfile::tempdir().unwrap();
        for real in ["eno1", "usb0"] {
            put(t.path(), &format!("sys/class/net/{real}/device/uevent"), "");
        }
        dev(t.path(), &[("eno1", 1000, 100)]);
        let a = read_net(t.path());
        dev(t.path(), &[("eno1", 1100, 110), ("usb0", 900_000, 90_000)]); // plugged in, with a past
        let b = read_net(t.path());
        assert_eq!(b.moved_since(&a), NetCounters { rx: 100, tx: 10 });
        dev(t.path(), &[("eno1", 1200, 120)]); // gone again
        let c = read_net(t.path());
        assert_eq!(c.moved_since(&b), NetCounters { rx: 100, tx: 10 });
        dev(t.path(), &[("eno1", 50, 5)]); // started again from zero
        assert_eq!(read_net(t.path()).moved_since(&c), NetCounters::default());
    }
}
