//! Reads the output of `ss -Htinp` (TCP connections with byte counts and the owning program).
//! Pure text in, plain values out: nothing here runs a command or keeps anything.

use regex::Regex;
use std::sync::OnceLock;

/// One TCP connection as `ss` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conn {
    /// The program that holds the socket. `None` when `ss` names none (another user's program).
    /// A socket shared by several programs (a Windows game and its helper) is given to the first one listed.
    pub program: Option<String>,
    /// That program's process.
    pub pid: Option<u32>,
    pub local: String,
    pub remote: String,
    pub sent: u64,
    pub received: u64,
}

impl Conn {
    /// A connection to this very computer (it never leaves the machine).
    pub fn is_loopback(&self) -> bool {
        let host = self.remote.rsplit_once(':').map_or(self.remote.as_str(), |x| x.0);
        let host = host.trim_start_matches('[').trim_end_matches(']');
        host.starts_with("127.") || host == "::1" || host.starts_with("::ffff:127.")
    }
}

fn program_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"\("((?:[^"\\]|\\.)*)",pid=(\d+)"#).expect("a fixed pattern"))
}

fn counter(details: &str, key: &str) -> u64 {
    details.split_whitespace().find_map(|t| t.strip_prefix(key)).and_then(|v| v.parse().ok()).unwrap_or(0)
}

fn unescape(name: &str) -> String {
    name.replace("\\\"", "\"").replace("\\\\", "\\")
}

/// Every connection in `text`. A line that does not look like one is skipped, so a half-written or
/// changed format loses connections instead of making up numbers.
pub fn parse_ss(text: &str) -> Vec<Conn> {
    let mut out: Vec<Conn> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if line.starts_with(char::is_whitespace) {
            // The detail line of the connection above it.
            if let Some(c) = out.last_mut() {
                c.sent = counter(line, "bytes_sent:");
                c.received = counter(line, "bytes_received:");
            }
            continue;
        }
        let (head, users) = match line.find("users:(") {
            Some(i) => (&line[..i], Some(&line[i..])),
            None => (line, None),
        };
        let f: Vec<&str> = head.split_whitespace().collect();
        if f.len() < 5 || f[1].parse::<u64>().is_err() || f[2].parse::<u64>().is_err() {
            continue;
        }
        // Wine's own server holds every socket of its programs too: it is only named when nobody else is.
        let mut held = users.into_iter().flat_map(|u| program_re().captures_iter(u)).map(|c| (unescape(&c[1]), c[2].parse().ok())).filter(|h| !h.0.is_empty());
        let first = held.next();
        let holder = if first.as_ref().is_some_and(|h| h.0.starts_with("wineserver")) { held.find(|h| !h.0.starts_with("wineserver")).or(first) } else { first };
        let (program, pid) = holder.map_or((None, None), |h| (Some(h.0), h.1));
        out.push(Conn { program, pid, local: f[3].to_string(), remote: f[4].to_string(), sent: 0, received: 0 });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Captured from a real machine, then rewritten: documentation address ranges, invented names and numbers.
    const SAMPLE: &str = "\
ESTAB      0      0                                192.0.2.10:55008                           198.51.100.80:1119  users:((\"BrowserMain\",pid=100,fd=368),(\"wineserver\",pid=90,fd=1856))
\t cubic wscale:7,10 rto:350 rtt:149.5/0.9 mss:1408 cwnd:10 bytes_sent:164340 bytes_acked:164341 bytes_received:2424765 segs_out:8286 segs_in:8483 send 753359bps
ESTAB      0      0                                192.0.2.10:60266                           203.0.113.91:443   users:((\"Agent.exe\",pid=105,fd=121))
\t cubic wscale:8,10 bytes_sent:605 bytes_acked:606 bytes_received:5395 segs_out:11
ESTAB      0      0                                    127.0.0.1:60486                              127.0.0.1:43977 users:((\"example.exe\",pid=200,fd=1152))
\t cubic bytes_sent:42 bytes_acked:43 segs_out:44
ESTAB      0      0                                192.0.2.10:47380                          198.51.100.58:8884
\t cubic wscale:12,10 bytes_sent:32807 bytes_acked:32808 bytes_received:38246 segs_out:6969
ESTAB      0      0                           [2001:db8::10]:41022                      [2001:db8:1::5]:443  users:((\"Web Content\",pid=300,fd=40))
\t cubic bytes_sent:1000 bytes_received:2000
ESTAB      0      0                                192.0.2.10:1000                           198.51.100.7:80  users:((\"we\\\"ird\",pid=301,fd=9))
\t cubic bytes_sent:1 bytes_received:2
";

    #[test]
    fn reads_programs_counters_and_addresses_from_captured_output() {
        let c = parse_ss(SAMPLE);
        assert_eq!(c.len(), 6);
        assert_eq!(c[0], Conn { program: Some("BrowserMain".into()), pid: Some(100), local: "192.0.2.10:55008".into(), remote: "198.51.100.80:1119".into(), sent: 164340, received: 2424765 });
        assert_eq!(c[1].program.as_deref(), Some("Agent.exe"));
        assert_eq!((c[1].sent, c[1].received), (605, 5395));
    }

    #[test]
    fn a_socket_shared_by_two_programs_goes_to_the_first() {
        assert_eq!(parse_ss(SAMPLE)[0].program.as_deref(), Some("BrowserMain"));
    }

    #[test]
    fn wines_own_server_is_only_named_when_nobody_else_holds_the_socket() {
        let line = |users: &str| parse_ss(&format!("ESTAB 0 0 192.0.2.1:1 198.51.100.1:2 users:({users})\n")).remove(0);
        let c = line("(\"wineserver\",pid=90,fd=5),(\"Quest.exe\",pid=91,fd=6)");
        assert_eq!((c.program.as_deref(), c.pid), (Some("Quest.exe"), Some(91)));
        let c = line("(\"wineserver\",pid=90,fd=5)");
        assert_eq!((c.program.as_deref(), c.pid), (Some("wineserver"), Some(90)));
    }

    #[test]
    fn a_connection_without_a_program_name_has_none() {
        let c = parse_ss(SAMPLE);
        assert_eq!(c[3].program, None);
        assert_eq!((c[3].sent, c[3].received), (32807, 38246));
    }

    #[test]
    fn names_with_spaces_and_quotes_and_ipv6_addresses() {
        let c = parse_ss(SAMPLE);
        assert_eq!(c[4].program.as_deref(), Some("Web Content"));
        assert_eq!(c[4].remote, "[2001:db8:1::5]:443");
        assert_eq!(c[5].program.as_deref(), Some("we\"ird"));
    }

    #[test]
    fn loopback_connections_are_recognised() {
        let c = parse_ss(SAMPLE);
        assert!(c[2].is_loopback());
        assert!(!c[0].is_loopback() && !c[4].is_loopback());
        let l = |r: &str| Conn { program: None, pid: None, local: String::new(), remote: r.into(), sent: 0, received: 0 }.is_loopback();
        assert!(l("[::1]:80") && l("[::ffff:127.0.0.1]:80") && !l("[::ffff:192.0.2.1]:80"));
    }

    #[test]
    fn missing_counters_are_zero_and_junk_is_skipped() {
        let t = "ESTAB 0 0 192.0.2.1:1 192.0.2.2:2\n\t cubic rto:200\nnot a connection line\nESTAB x 0 a b\n\n";
        let c = parse_ss(t);
        assert_eq!(c.len(), 1);
        assert_eq!((c[0].sent, c[0].received), (0, 0));
        assert!(parse_ss("").is_empty());
        // A detail line with nothing before it belongs to nobody.
        assert!(parse_ss("\t bytes_sent:5\n").is_empty());
    }
}
