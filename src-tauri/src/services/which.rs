//! Which failed units may be started again from the window, and what has to be said first. Pure: everything it knows
//! comes from what `systemctl show` says about the unit. The default is careful: what cannot be read is not offered,
//! and a unit that belongs to the session, to starting up, to sleep or to a drive is never offered.

use std::collections::HashMap;

/// One unit as `systemctl show` tells it: of the system, or one of the owner's own.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unit(HashMap<String, String>, bool);

impl Unit {
    /// The blocks of `systemctl show -- a b c`, one for each unit.
    pub fn parse(text: &str, system: bool) -> Vec<Unit> {
        // In a list, a name with a backslash is put in quotes and its backslashes are doubled.
        let value = |k: &str, v: &str| if k != "Description" && v.contains('"') { v.replace('"', "").replace("\\\\", "\\") } else { v.to_string() };
        let unit = |block: &str| {
            let mut all: HashMap<String, String> = HashMap::new();
            for (k, v) in block.lines().filter_map(|l| l.split_once('=')) {
                match all.get_mut(k) {
                    // A line for each command, and for each address.
                    Some(old) if matches!(k, "ExecStart" | "Listen") => *old = format!("{old}\n{}", value(k, v.trim())),
                    _ => _ = all.insert(k.to_string(), value(k, v.trim())),
                }
            }
            Unit(all, system)
        };
        text.split("\n\n").map(unit).filter(|u| !u.0.is_empty()).collect()
    }

    pub fn system(&self) -> bool {
        self.1
    }

    pub fn get(&self, key: &str) -> &str {
        self.0.get(key).map_or("", String::as_str)
    }

    pub fn list(&self, key: &str) -> impl Iterator<Item = &str> {
        self.get(key).split_whitespace()
    }

    /// Whether this is the unit `name` calls (a unit can have more than one name).
    pub fn is(&self, name: &str) -> bool {
        self.get("Id") == name || self.list("Names").any(|n| n == name)
    }

    /// Its own words for itself, or its name without the ending.
    pub fn title(&self) -> String {
        let d = crate::apps::clean_text(self.get("Description"), 120);
        if d.is_empty() || self.is(&d) { crate::changes::unit_label(self.get("Id")) } else { d }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum May {
    Yes,
    /// Offered, with this said before.
    Careful(String),
    /// Not offered, for this reason.
    No(String),
}

/// What else the rules look at.
#[derive(Clone, Debug, Default)]
pub struct Around {
    /// The PC has a network connection right now.
    pub online: bool,
    /// The names of units that run now and that would be stopped by starting this one.
    pub would_stop: Vec<String>,
    /// Units the start sets off as well (without those every start brings along).
    pub with: Vec<Unit>,
    /// There is more, and Lunaris could not see what.
    pub unseen: bool,
}

/// More than this and the question would be a list nobody reads.
pub const MOST_WITH: usize = 12;

const SESSION: &str = "Starting it again can end your session and close everything that is open.";
const SLEEP: &str = "It belongs to sending the PC to sleep or switching it off, and is not meant to run in between.";
const BOOT: &str = "It only runs while the PC starts or switches off. The next start runs it again.";
const CRYPT: &str = "It unlocks an encrypted drive while the PC starts. Starting it again could cut the drive off.";
const SWAP: &str = "It sets up extra memory (swap) that the running system may be using.";
const DRIVE: &str = "It prepares a drive and can change what is on it.";
const UPDATE: &str = "It belongs to installing updates, and Lunaris never does that. Start it yourself when it suits you.";
const ONE_JOB: &str = "Another program started it for one job. Do that again in the program.";
const POWER: &str = "Its settings say that the PC restarts or switches off when it ends or fails.";
const NOT_READ: &str = "Lunaris could not read what this is.";
const NOT_SEEN: &str = "Lunaris could not see what it starts.";
const NOT_ALL_SEEN: &str = "Lunaris could not see everything that starting it would set off.";
const WIRELESS: &str = "It switches wireless off.";
const SHELL: &str = "It opens a terminal with full rights that asks for no password.";
const NO_ORDER: &str = "It does not follow the usual order of services, so Lunaris cannot tell when it is meant to run.";
const OTHER_STATE: &str = "Its settings say that the system switches to another state when it ends or fails.";
const NET: &str = "Your network connection may drop while it starts.";
const VPN: &str = "Your connection may drop while it starts, and can stay off until the VPN is up.";
const KILL_SWITCH: &str = "It can block every connection until the VPN is up, so the PC may stay offline.";
const FIREWALL: &str = "It decides which connections are allowed, so a connection may drop.";

/// Names (up to an `@`), each alone or as a beginning (with a `*`). The first list that has the name decides.
const NEVER: [(&[&str], &str); 10] = [
    (
        &[
            "display-manager", "seatd", "gdm", "gdm3", "sddm", "lightdm", "lxdm", "greetd", "ly", "xdm", "slim", "nodm", "entrance", "emptty", "lemurs", "cosmic-greeter*", "plasmalogin", "user", "user-runtime-dir", "systemd-logind", "elogind",
            "systemd-user-sessions", "systemd-homed*", "getty", "autovt", "kmsconvt", "serial-getty", "console-getty", "container-getty", "dbus", "dbus-broker", "dbus-daemon", "gnome-session*", "gnome-shell*", "org.gnome.Shell*", "plasma-kwin*",
            "plasma-ksmserver", "plasma-workspace*", "wayland-wm*", "wayland-session*", "uwsm*", "hyprland*", "sway", "sway-session", "niri*", "labwc*", "river*", "cosmic-session*", "cosmic-comp*", "xfce4-session*", "lxqt-session*", "gamescope-session*", "lunaris",
        ],
        SESSION,
    ),
    (&["systemd-suspend*", "systemd-hibernate*", "systemd-hybrid-sleep*", "nvidia-suspend*", "nvidia-hibernate*", "nvidia-resume*", "systemd-poweroff", "systemd-reboot", "systemd-halt", "systemd-kexec", "systemd-soft-reboot", "netctl-sleep"], SLEEP),
    (&["rfkill-block"], WIRELESS),
    (&["debug-shell", "console-shell"], SHELL),
    (&["systemd-cryptsetup*", "systemd-veritysetup*", "systemd-integritysetup*", "cryptsetup*", "cryptdisks*", "clevis-luks*"], CRYPT),
    (&["systemd-zram-setup", "systemd-mkswap", "zramswap", "zramd", "zram-config*", "zram-generator*"], SWAP),
    (&["systemd-makefs", "systemd-growfs*", "systemd-repart", "systemd-fsck*", "systemd-quotacheck*", "e2scrub*", "fsck*", "systemd-factory-reset*", "systemd-sysinstall*", "mdadm-grow-continue", "daxdev-reconfigure"], DRIVE),
    (&["packagekit-offline-update", "fwupd-offline-update", "dnf-system-upgrade*", "dnf5-offline*", "dnf-automatic*", "dnf5-automatic*", "yum-cron*", "systemd-sysupdate*", "dbus-org.freedesktop.sysupdate1", "apt-daily-upgrade", "unattended-upgrades", "system-update*", "pacman-offline*", "transactional-update*", "rpm-ostreed-automatic", "bootc-fetch-apply-updates"], UPDATE),
    (&["rescue", "emergency", "initrd-*", "dracut-*", "plymouth-*", "halt-local", "rc-local", "systemd-switch-root", "mkinitcpio-generate-shutdown-ramfs", "systemd-bsod"], BOOT),
    (&["dbus-:*", "run-*"], ONE_JOB),
];

/// Offered, but not without a word: these can cut a connection.
const NETWORK: &[&str] = &["NetworkManager", "systemd-networkd", "systemd-resolved", "iwd", "wpa_supplicant*", "dhcpcd*", "dhclient*", "connman*", "netctl*", "wicked*", "networking", "network", "netplan*", "tailscaled", "dnsmasq", "unbound", "stubby", "dnscrypt-proxy", "resolvconf", "systemd-rfkill", "ppp", "pppd*", "teamd"];
/// Offered with a word whether there is a connection now or not: one of these can keep it off.
const VPNS: &[&str] = &["wg-quick", "openvpn*", "openconnect*", "strongswan*", "ipsec", "vpnc*", "nordvpn*", "mullvad-*", "protonvpn*", "proton-vpn*", "expressvpn*", "surfshark*", "windscribe*", "piavpn*", "xl2tpd", "warp-svc"];
const FIREWALLS: &[&str] = &["nftables", "iptables", "ip6tables", "ufw", "firewalld", "shorewall*", "opensnitch*"];

/// Jobs that can read a whole drive, or all its names, by the unit's name; and the programs that do that whenever they
/// run. A short list on purpose: nothing is said of what is not in it.
const LONG_JOBS: &[&str] = &["btrfs-scrub", "btrfs-balance", "btrfs-defrag", "xfs_scrub", "xfs_scrub_media", "xfs_scrub_all", "zfs-scrub", "zfs-scrub-weekly", "zfs-scrub-monthly", "raid-check", "mdcheck_start", "mdcheck_continue", "updatedb", "plocate-updatedb", "mlocate-updatedb", "borgmatic", "beesd", "aidecheck"];
const LONG_PROGRAMS: &[&str] = &["updatedb", "updatedb.plocate", "updatedb.mlocate", "xfs_scrub", "xfs_scrub_all", "mdcheck", "checkarray", "raid-check", "fsck", "e2fsck", "badblocks", "borg", "borgmatic", "restic", "rsnapshot", "rdiff-backup", "duplicity", "snapraid", "duperemove", "beesd", "clamscan", "clamdscan", "aide"];
/// Programs with many jobs, of which these take long.
const LONG_WORDS: [(&str, &[&str]); 2] = [("btrfs", &["scrub", "balance", "check", "defragment"]), ("zpool", &["scrub"])];
/// Servers that answer other PCs as they are set up at first: by the name of the unit or of the program, and those whose
/// unit is not called after it (the program `ssh` is the one that goes out).
const SERVERS: &[&str] = &["sshd", "dropbear", "smbd", "nmbd", "ksmbd", "rpc.nfsd", "vsftpd", "proftpd", "pure-ftpd", "in.tftpd", "ftpd", "httpd", "apache2", "nginx", "lighttpd", "caddy", "xrdp", "vncserver", "x11vnc", "krfb", "sunshine", "jellyfin", "minidlnad", "syncthing"];
const SERVER_UNITS: &[&str] = &["ssh", "smb", "nmb", "samba", "nfs-server", "nfs-kernel-server", "tftpd", "rsyncd", "plexmediaserver", "minidlna"];
/// These run another program, which is in their own words.
const RUNS_ANOTHER: [&str; 11] = ["sh", "bash", "dash", "zsh", "env", "nice", "ionice", "chrt", "flock", "timeout", "systemd-inhibit"];

/// Being pulled in by one of these means: it runs on the way to sleep, or to off.
const TO_SLEEP: [&str; 14] = [
    "sleep.target", "suspend.target", "hibernate.target", "hybrid-sleep.target", "suspend-then-hibernate.target", "systemd-suspend.service", "systemd-hibernate.service", "systemd-hybrid-sleep.service", "systemd-suspend-then-hibernate.service", "shutdown.target",
    "poweroff.target", "reboot.target", "halt.target", "kexec.target",
];

/// Being pulled in by one of these means: it belongs to the first moments of the PC, or to the last ones.
const EARLY: [&str; 11] = ["sysinit.target", "basic.target", "local-fs.target", "local-fs-pre.target", "swap.target", "cryptsetup.target", "cryptsetup-pre.target", "veritysetup.target", "integritysetup.target", "network-pre.target", "final.target"];
/// Targets of ordinary running.
const RUNNING: [&str; 6] = ["multi-user.target", "graphical.target", "default.target", "network.target", "network-online.target", "remote-fs.target"];
/// Targets that put the whole system into another state, besides those of sleep and off.
const STATES: [&str; 7] = ["rescue.target", "emergency.target", "exit.target", "soft-reboot.target", "factory-reset.target", "system-update.target", "ctrl-alt-del.target"];

/// A name that says that it takes things away, or brings programs up to date.
const TAKES_AWAY: [&str; 9] = ["clean", "prune", "purge", "vacuum", "trim", "rotate", "paccache", "expire", "tmpfiles"];
const BRINGS_UP_TO_DATE: [&str; 2] = ["update", "upgrade"];

fn listed(name: &str, list: &[&str]) -> bool {
    let stem = crate::changes::unit_label(name);
    let base = stem.split('@').next().unwrap_or("");
    list.iter().any(|l| l.strip_suffix('*').map_or(base == *l, |start| stem.starts_with(start)))
}

/// What a unit that starts another one does, by its ending. None for a service.
pub fn watches(name: &str) -> Option<&'static str> {
    match name.rsplit_once('.')?.1 {
        "path" => Some("It watches a file or folder"),
        "timer" => Some("It is a clock"),
        "socket" => Some("It waits for connections"),
        _ => None,
    }
}

/// What must not be set off from here in any way, by its name or by what its settings say.
fn harmful(u: &Unit) -> Option<&'static str> {
    if let Some((_, why)) = NEVER.iter().find(|(list, _)| named(u, list)) {
        return Some(why);
    }
    if ["WantedBy", "RequiredBy", "UpheldBy", "BoundBy", "Requires", "Requisite", "BindsTo", "Wants"].iter().flat_map(|k| u.list(k)).any(|n| TO_SLEEP.contains(&n)) {
        return Some(SLEEP);
    }
    if ["SuccessAction", "FailureAction", "StartLimitAction", "JobTimeoutAction"].iter().any(|k| !matches!(u.get(k), "" | "none")) {
        return Some(POWER);
    }
    let after = |list: &str, modes: &[&str]| {
        u.list(list).any(|n| !matches!(n.rsplit_once('.').map(|x| x.1), Some("service" | "timer" | "path" | "socket"))) || (u.list(list).next().is_some() && modes.iter().any(|m| matches!(u.get(m), "isolate" | "flush")))
    };
    // Older versions spell the second one's name with one letter less.
    (after("OnFailure", &["OnFailureJobMode"]) || after("OnSuccess", &["OnSuccessJobMode", "OnSuccesJobMode"])).then_some(OTHER_STATE)
}

/// Why a unit that only comes along keeps the other one from being started. Drives and jobs of the first moments that a
/// service needs are fine; what cannot be started at all is not started.
fn harmful_along(u: &Unit) -> Option<&'static str> {
    let id = u.get("Id");
    match id.rsplit_once('.').map_or("", |x| x.1) {
        "target" => (TO_SLEEP.contains(&id) || STATES.contains(&id) || id.starts_with("initrd")).then_some("It puts the whole system into another state."),
        "swap" => Some(SWAP),
        "service" | "timer" | "path" | "socket" => harmful(u),
        _ => None,
    }
}

/// Why nobody should start this unit from here, whether by hand or through what sets it off.
fn never(u: &Unit) -> Option<&'static str> {
    let id = u.get("Id");
    match id.rsplit_once('.').map_or("", |x| x.1) {
        "service" | "timer" | "path" | "socket" => {}
        "mount" | "automount" => return Some("It is a drive or a folder, not a service. The Storage page shows the drives."),
        "swap" => return Some(SWAP),
        "device" => return Some("It stands for a device, and comes back when the device does."),
        "target" => return Some("It stands for a whole group of services, and starting it would start all of them."),
        "scope" | "slice" => return Some("It is a group of running programs, not something that can be started."),
        _ => return Some(NOT_READ),
    }
    match u.get("LoadState") {
        "loaded" => {}
        "not-found" => return Some("Its settings file is gone, so there is nothing to start."),
        "masked" => return Some("It is switched off for good (masked)."),
        "bad-setting" | "error" => return Some("There is a mistake in its settings file, so the system cannot start it."),
        _ => return Some(NOT_READ),
    }
    if let Some(why) = harmful(u) {
        return Some(why);
    }
    if u.get("Transient") == "yes" {
        return Some(ONE_JOB);
    }
    if !id.ends_with(".service") {
        return None;
    }
    let by = |list: &[&str]| u.list("WantedBy").chain(u.list("RequiredBy")).any(|n| list.contains(&n) || (list == EARLY && n.starts_with("initrd")));
    match u.get("Type") {
        "" => Some(NOT_READ),
        // Without the usual dependencies a job can be part of the first or the last moments of the PC, or a server that
        // sets up its own order.
        "oneshot" if u.system() && set_off_by(u).is_none() => match u.get("DefaultDependencies") {
            _ if id.starts_with("systemd-") => Some(BOOT),
            "yes" => None,
            _ if by(&EARLY) => Some(BOOT),
            _ if by(&RUNNING) => None,
            _ => Some(NO_ORDER),
        },
        _ => None,
    }
}

/// Whether any of its names is in the list: `display-manager.service` is whichever one is installed.
fn named(u: &Unit, list: &[&str]) -> bool {
    std::iter::once(u.get("Id")).chain(u.list("Names")).any(|n| listed(n, list))
}

/// How a job that is not meant to be started by hand comes to run.
fn set_off_by(u: &Unit) -> Option<&'static str> {
    u.list("TriggeredBy").find_map(|t| match t.rsplit_once('.')?.1 {
        "timer" => Some("It does one job and ends, and a clock starts it at set times."),
        "path" => Some("It does one job and ends, and something else starts it when a file changes."),
        _ => None,
    })
}

/// What its name says that it does to the PC, as the end of a sentence.
fn by_its_name(u: &Unit) -> Option<&'static str> {
    let id = u.get("Id").to_lowercase();
    if TAKES_AWAY.iter().any(|w| id.contains(w)) {
        return Some("cleans up, so it may delete what it is set to delete.");
    }
    (!id.contains("updatedb") && BRINGS_UP_TO_DATE.iter().any(|w| id.contains(w))).then_some("brings something up to date, so it may change what is installed.")
}

/// The words of each of its commands, without the folders: "/usr/bin/btrfs scrub" is "btrfs" and "scrub". The times of its
/// last run, which stand beside them, are left out.
fn commands(u: &Unit) -> Vec<Vec<&str>> {
    let words = |line| {
        let argv = str::split_once(line, "argv[]=")?.1;
        let argv = argv.split_once(" ; ignore_errors=").map_or(argv, |x| x.0);
        Some(argv.split(|c: char| c.is_whitespace() || ";&|()'".contains(c)).filter_map(|w| w.rsplit('/').next()).filter(|w| !w.is_empty()).collect())
    };
    u.get("ExecStart").lines().filter_map(words).collect()
}

/// Whether a command is one of these programs, or hands on to one in its words.
fn runs(words: &[&str], list: &[&str]) -> bool {
    let is = |w: &&str| list.contains(w) || (w.starts_with("fsck.") && list.contains(&"fsck"));
    words.first().is_some_and(|first| is(first) || (RUNS_ANOTHER.contains(first) && words.iter().any(is)))
}

/// Whether it may keep a drive busy for a long time, as far as its name and its commands tell.
fn takes_long(u: &Unit) -> bool {
    let one_of_many = |w: &[&str]| LONG_WORDS.iter().any(|(program, jobs)| runs(w, &[program]) && w.iter().any(|x| jobs.contains(x)));
    u.get("Id").ends_with(".service") && (named(u, LONG_JOBS) || commands(u).iter().any(|w| runs(w, LONG_PROGRAMS) || one_of_many(w)))
}

/// Whether other PCs may be able to reach it while it is on. A socket's own addresses decide, and for what a socket
/// starts, that socket does.
fn reachable(u: &Unit) -> bool {
    let id = u.get("Id");
    if id.ends_with(".socket") {
        let address = |l: &str| {
            let a = l.rsplit_once(" (").map_or(l, |x| x.0);
            // "[fe80::1%eth0]:80": which way it goes says nothing about who can.
            let a = match (a.find('%'), a.find(']')) { (Some(z), Some(e)) if z < e => format!("{}{}", &a[..z], &a[e..]), _ => a.to_string() };
            a.parse::<std::net::SocketAddr>().ok()
        };
        return u.get("Listen").lines().filter_map(address).any(|a| !a.ip().is_loopback());
    }
    let by_socket = u.list("TriggeredBy").any(|t| t.ends_with(".socket"));
    id.ends_with(".service") && (named(u, SERVER_UNITS) || named(u, SERVERS) || (!by_socket && commands(u).iter().any(|w| runs(w, SERVERS))))
}

/// What `of` ("It", "That") may do to a drive, and who may reach it.
fn takes_and_reaches(u: &Unit, of: &str) -> Vec<String> {
    let long = takes_long(u).then(|| format!("{of} may work on a drive for a long time, and the PC can be slower until it is done."));
    let reach = reachable(u).then(|| format!("Other PCs may be able to reach {} while it runs.", of.to_lowercase()));
    long.into_iter().chain(reach).collect()
}

/// Whether this unit may be started again, with what has to be said. `behind`: what it starts, for one that sets
/// something off.
pub fn may(u: &Unit, behind: &[&Unit], around: &Around) -> May {
    if let Some(why) = never(u) {
        return May::No(why.into());
    }
    if u.get("CanStart") != "yes" || u.get("RefuseManualStart") == "yes" {
        return May::No("The system does not let anyone start it by hand.".into());
    }
    if let Some((b, why)) = behind.iter().find_map(|b| Some((b, never(b)?))) {
        return May::No(format!("It starts “{}”. {why}", b.title()));
    }
    // What it starts has to be known before it is offered.
    if watches(u.get("Id")).is_some() && (behind.is_empty() || u.list("Triggers").any(|t| !behind.iter().any(|b| b.is(t)))) {
        return May::No(NOT_SEEN.into());
    }
    if around.unseen {
        return May::No(NOT_ALL_SEEN.into());
    }
    if let Some((x, why)) = around.with.iter().find_map(|x| Some((x, harmful_along(x)?))) {
        return May::No(format!("It can also start “{}”. {why}", x.title()));
    }
    if around.with.len() > MOST_WITH {
        return May::No(format!("It would start {} other things as well.", around.with.len()));
    }
    if !around.would_stop.is_empty() {
        return May::No(format!("Starting it would stop something that runs now: {}.", around.would_stop.join(", ")));
    }
    let mut say = vec![];
    for x in std::iter::once(&u).chain(behind).copied().chain(&around.with) {
        let lower = x.get("Id").to_lowercase();
        let kill = ["killswitch", "kill-switch", "kill_switch"].iter().any(|k| lower.contains(k));
        let net = if kill { KILL_SWITCH } else if named(x, VPNS) { VPN } else if named(x, FIREWALLS) { FIREWALL } else if around.online && named(x, NETWORK) { NET } else { continue };
        if !say.iter().any(|s| s == net) {
            say.push(net.to_string());
        }
    }
    if u.get("Type") == "oneshot" {
        let when = if u.system() { "when the PC starts" } else { "when you log in" };
        say.push(match set_off_by(u) {
            Some(how) => format!("{how} Starting it does that job now."),
            None if u.get("RemainAfterExit") == "yes" => format!("It sets something up, usually {when}. Starting it does that now."),
            None => format!("It does one job and ends, usually {when}. Starting it does that job now."),
        });
    }
    let of_that = |x: &Unit| by_its_name(x).map(|w| format!("Going by its name that {w}")).into_iter().chain(takes_and_reaches(x, "That")).collect::<Vec<_>>();
    if u.get("Id").ends_with(".service") {
        say.extend(by_its_name(u).map(|what| format!("Going by its name it {what}")));
    } else if !u.get("Id").ends_with(".socket") {
        // A clock whose time has passed, or a watcher whose file is there, starts it at once.
        for b in behind {
            let what = of_that(b);
            if !what.is_empty() || b.get("Type") == "oneshot" {
                say.push(std::iter::once(format!("It may start “{}” right away.", b.title())).chain(what).collect::<Vec<_>>().join(" "));
            }
        }
    }
    say.extend(takes_and_reaches(u, "It"));
    for x in &around.with {
        let what = if x.get("Id").ends_with(".service") { of_that(x) } else { takes_and_reaches(x, "That") };
        if !what.is_empty() {
            say.push(format!("“{}” comes with it. {}", x.title(), what.join(" ")));
        }
    }
    if say.is_empty() { May::Yes } else { May::Careful(say.join(" ")) }
}

/// "1min 30s" in microseconds, as `systemctl show` writes a length of time. None for "infinity" and what is not one.
pub fn span_us(text: &str) -> Option<u64> {
    let mut all = 0u64;
    for part in text.split_whitespace() {
        let at = part.find(|c: char| !c.is_ascii_digit() && c != '.')?;
        let n: f64 = part[..at].parse().ok()?;
        let unit: f64 = match &part[at..] {
            "us" => 1.0,
            "ms" => 1e3,
            "s" => 1e6,
            "min" => 60e6,
            "h" => 3600e6,
            "d" => 86_400e6,
            "w" => 604_800e6,
            "month" => 2_629_800e6,
            "y" => 31_557_600e6,
            _ => return None,
        };
        all = all.saturating_add((n * unit) as u64);
    }
    (!text.trim().is_empty()).then_some(all)
}

/// Whether the system would refuse a start because there were too many a short time ago (`now_us` since the PC started).
pub fn held_back(u: &Unit, now_us: u64) -> bool {
    if u.get("Result") != "start-limit-hit" {
        return false;
    }
    let since = u.get("StateChangeTimestampMonotonic").parse::<u64>().map_or(0, |t| now_us.saturating_sub(t));
    span_us(u.get("StartLimitIntervalUSec")).is_none_or(|limit| since < limit)
}
