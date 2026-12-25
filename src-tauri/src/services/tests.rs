use super::which::{held_back, may, span_us, watches, Around, May, Unit};
use super::*;
use crate::runner::StreamHandle;
use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};

const OK: &[(&str, &str)] = &[("LoadState", "loaded"), ("CanStart", "yes"), ("ActiveState", "failed"), ("SubState", "failed"), ("Result", "exit-code"), ("DefaultDependencies", "yes"), ("Transient", "no"), ("Conflicts", "shutdown.target"), ("FailureAction", "none"), ("InvocationID", "a1"), ("StateChangeTimestampMonotonic", "1000"), ("StartLimitIntervalUSec", "10s"), ("NRestarts", "0"), ("Requires", "basic.target")];

fn text(id: &str, more: &[(&str, &str)]) -> String {
    let mut all: std::collections::BTreeMap<&str, &str> = OK.iter().copied().collect();
    all.insert("Id", id);
    if id.ends_with(".service") {
        all.insert("Type", "simple");
    }
    all.extend(more.iter().copied());
    all.iter().map(|(k, v)| format!("{k}={v}\n")).collect()
}
fn unit(system: bool, id: &str, more: &[(&str, &str)]) -> Unit {
    Unit::parse(&text(id, more), system).remove(0)
}
fn alone(system: bool, id: &str, more: &[(&str, &str)]) -> May {
    may(&unit(system, id, more), &[], &Around::default())
}
fn why(m: May) -> String {
    match m {
        May::No(w) => w,
        other => panic!("offered: {other:?}"),
    }
}
fn warned(m: May) -> String {
    match m {
        May::Careful(w) => w,
        other => panic!("not careful: {other:?}"),
    }
}

#[test]
fn an_ordinary_service_may_be_started_again() {
    assert_eq!(alone(true, "example-sync.service", &[]), May::Yes);
    assert_eq!(alone(false, "example-sync@work.service", &[]), May::Yes);
    assert_eq!(alone(true, "cups.service", &[("Type", "notify"), ("TriggeredBy", "cups.socket cups.path")]), May::Yes);
}

#[test]
fn what_can_end_the_session_or_cut_something_off_is_never_offered() {
    #[rustfmt::skip]
    let session = ["sddm.service", "gdm.service", "ly@tty2.service", "lightdm.service", "greetd.service", "display-manager.service", "user@1000.service", "user-runtime-dir@1000.service", "systemd-logind.service", "systemd-user-sessions.service",
        "getty@tty1.service", "serial-getty@ttyS0.service", "dbus.service", "dbus.socket", "dbus-broker.service", "org.gnome.Shell@wayland.service", "gnome-session-manager@gnome.service", "plasma-kwin_wayland.service", "wayland-wm@hyprland.service", "lunaris.service"];
    for name in session {
        assert!(why(alone(true, name, &[])).contains("end your session"), "{name}");
        assert!(why(alone(false, name, &[])).contains("end your session"), "{name}");
    }
    for name in ["systemd-suspend.service", "systemd-hibernate-resume.service", "nvidia-suspend.service", "nvidia-resume.service", "systemd-poweroff.service"] {
        assert!(why(alone(true, name, &[("Type", "oneshot")])).contains("sleep"), "{name}");
    }
    #[rustfmt::skip]
    let others = [("home-maren-data.mount", "drive"), ("mnt-data.automount", "drive"), ("dev-zram0.swap", "swap"), ("dev-sda.device", "device"), ("multi-user.target", "group of services"), ("session-3.scope", "running programs"), ("user.slice", "running programs"),
        ("systemd-cryptsetup@luks\\x2dhome.service", "encrypted"), ("systemd-zram-setup@zram0.service", "swap"), ("systemd-fsck@dev-sda1.service", "drive"), ("packagekit-offline-update.service", "updates"), ("apt-daily-upgrade.timer", "updates"), ("rescue.service", "starts or switches off"),
        ("run-u42.service", "one job"), ("dbus-:1.2-org.example.App@0.service", "one job")];
    for (name, word) in others {
        assert!(why(alone(true, name, &[("Type", "oneshot")])).contains(word), "{name}");
    }
}

#[test]
fn what_switches_wireless_off_updates_or_opens_a_shell_is_never_offered() {
    for (name, word) in [("rfkill-block@all.service", "wireless"), ("netctl-sleep.service", "sleep"), ("systemd-sysupdate.service", "updates"), ("systemd-sysupdate-reboot.timer", "updates"), ("systemd-sysupdate@example.service", "updates"), ("debug-shell.service", "full rights"),
        ("systemd-factory-reset@1.service", "what is on it"), ("systemd-sysinstall@1.service", "what is on it"), ("mdadm-grow-continue@md0.service", "what is on it"), ("daxdev-reconfigure@dax0.0.service", "what is on it"), ("systemd-bsod.service", "starts or switches off")] {
        assert!(why(alone(true, name, &[("Type", "oneshot")])).contains(word), "{name}");
    }
    assert!(warned(alone(true, "rfkill-unblock@all.service", &[("Type", "oneshot")])).contains("does one job"));
}

#[test]
fn a_service_without_the_usual_order_gets_a_true_reason() {
    let server = |more: &[(&str, &str)]| alone(true, "example-server.service", &[&[("Type", "oneshot"), ("DefaultDependencies", "no"), ("RemainAfterExit", "yes")], more].concat());
    // One that stays on for the whole session, like a file server.
    let w = warned(server(&[("WantedBy", "multi-user.target")]));
    assert_eq!(w, "It sets something up, usually when the PC starts. Starting it does that now.");
    // Nothing says when it runs, so nothing is claimed about it.
    let w = why(server(&[]));
    assert!(w.contains("cannot tell when it is meant to run") && !w.contains("only runs while"), "{w}");
    assert!(why(server(&[("WantedBy", "sysinit.target")])).contains("The next start runs it again"));
}

#[test]
fn names_with_a_backslash_come_quoted_in_a_list() {
    let u = &Unit::parse("Id=dev-a\\x2db.device\nNames=\"dev-a\\\\x2db.device\" other.device\nRequires=\"example@a\\\\x2db.service\" basic.target\nDescription=A \"good\" one\n", true)[0];
    assert!(u.is("dev-a\\x2db.device") && u.is("other.device"));
    assert_eq!(u.list("Requires").collect::<Vec<_>>(), ["example@a\\x2db.service", "basic.target"]);
    assert_eq!(u.title(), "A \"good\" one");
}

#[test]
fn another_name_for_it_counts_too() {
    assert!(why(alone(true, "example-dm.service", &[("Names", "example-dm.service display-manager.service")])).contains("end your session"));
    // A name that only looks like one on the list is not on it.
    assert_eq!(alone(true, "lyrics.service", &[]), May::Yes);
    assert_eq!(alone(true, "user-list.service", &[]), May::Yes);
}

#[test]
fn a_job_of_the_first_or_last_moments_is_left_to_them() {
    let job = |id: &str, more: &[(&str, &str)]| alone(true, id, &[&[("Type", "oneshot")], more].concat());
    assert!(why(job("systemd-modules-load.service", &[("DefaultDependencies", "no")])).contains("The next start runs it again"));
    assert!(why(job("example-early.service", &[("DefaultDependencies", "no"), ("RequiredBy", "sysinit.target")])).contains("The next start runs it again"));
    assert!(why(job("example-lock.service", &[("WantedBy", "sleep.target")])).contains("sleep"));
    assert!(why(job("example-off.service", &[("RequiredBy", "shutdown.target")])).contains("sleep"));
    assert!(why(alone(true, "example-nap.service", &[("Requires", "basic.target suspend.target")])).contains("sleep"));
    // The daily tidying of temporary files is one of the first moments' own, but a clock runs it.
    let w = warned(job("systemd-tmpfiles-clean.service", &[("DefaultDependencies", "no"), ("TriggeredBy", "systemd-tmpfiles-clean.timer")]));
    assert!(w.contains("a clock starts it") && w.contains("may delete"), "{w}");
}

#[test]
fn what_the_system_would_refuse_or_answer_with_more_is_not_offered() {
    let no = |more: &[(&str, &str)]| why(alone(true, "example-sync.service", more));
    assert!(no(&[("LoadState", "masked")]).contains("switched off for good"));
    assert!(no(&[("LoadState", "not-found")]).contains("gone"));
    assert!(no(&[("LoadState", "bad-setting")]).contains("mistake"));
    assert!(no(&[("LoadState", "")]).contains("could not read"));
    assert!(no(&[("Type", "")]).contains("could not read"));
    assert!(no(&[("CanStart", "no")]).contains("by hand"));
    assert!(no(&[("RefuseManualStart", "yes")]).contains("by hand"));
    assert!(no(&[("Transient", "yes")]).contains("one job"));
    for key in ["FailureAction", "SuccessAction", "StartLimitAction", "JobTimeoutAction"] {
        assert!(no(&[(key, "reboot-force")]).contains("restarts or switches off"), "{key}");
    }
    assert!(no(&[("OnFailure", "example-mail.service rescue.target")]).contains("another state"));
    assert_eq!(alone(true, "example-sync.service", &[("OnFailure", "example-mail.service")]), May::Yes);
    let stops = Around { would_stop: vec!["Example firewall".into()], ..Default::default() };
    assert!(why(may(&unit(true, "example-sync.service", &[]), &[], &stops)).ends_with("stop something that runs now: Example firewall."));
    assert_eq!(may(&Unit::default(), &[], &Around::default()), May::No("Lunaris could not read what this is.".into()));
}

#[test]
fn a_warning_says_what_can_happen() {
    let online = Around { online: true, ..Default::default() };
    for name in ["NetworkManager.service", "wpa_supplicant@wlan0.service", "systemd-resolved.service", "systemd-rfkill.service", "ppp@home.service", "teamd@team0.service"] {
        assert!(warned(may(&unit(true, name, &[]), &[], &online)).contains("network connection may drop"), "{name}");
        assert_eq!(alone(true, name, &[]), May::Yes, "without a connection there is none to drop: {name}");
    }
    // A VPN that does not come up can keep everything else off as well, whether there is a connection now or not.
    for name in ["wg-quick@home.service", "openvpn-client@work.service", "nordvpnd.service"] {
        assert!(warned(alone(true, name, &[])).contains("can stay off until the VPN is up"), "{name}");
    }
    for name in ["nordvpnd-killswitch.service", "example-kill-switch.service"] {
        assert!(warned(alone(true, name, &[("Type", "oneshot"), ("RemainAfterExit", "yes")])).contains("may stay offline"), "{name}");
    }
    assert!(warned(alone(true, "nftables.service", &[])).contains("which connections are allowed"));
    assert!(warned(alone(true, "example-index.service", &[("Type", "oneshot")])).contains("when the PC starts. Starting it does that job now."));
    assert!(warned(alone(false, "example-index.service", &[("Type", "oneshot")])).contains("when you log in"));
    assert!(warned(alone(false, "example-cleanup.service", &[])).contains("may delete"));
    assert!(warned(alone(true, "example-update.service", &[("Type", "oneshot")])).contains("may change what is installed"));
    assert!(!warned(alone(true, "plocate-updatedb.service", &[("Type", "oneshot")])).contains("installed"));
}

#[test]
fn what_sets_something_off_is_judged_with_what_it_sets_off() {
    let t = |b: Unit| may(&unit(false, "example.timer", &[("Triggers", b.get("Id"))]), &[&b], &Around::default());
    assert_eq!(t(unit(false, "example-sync.service", &[])), May::Yes);
    let w = warned(t(unit(false, "example-prune.service", &[("Description", "Example tidy-up"), ("Type", "oneshot")])));
    assert_eq!(w, "It may start “Example tidy-up” right away. Going by its name that cleans up, so it may delete what it is set to delete.");
    assert!(why(t(unit(false, "example-gone.service", &[("LoadState", "not-found")]))).starts_with("It starts “example-gone”. Its settings file is gone"));
    assert!(why(t(unit(true, "systemd-suspend.service", &[]))).contains("sleep"));
    assert!(why(may(&unit(false, "example.path", &[("Triggers", "example.service")]), &[], &Around::default())).contains("what it starts"));
    assert_eq!(watches("example.service"), None);
}

/// What `systemctl show` says of a command: `argv`, with its program first.
fn runs(argv: &str) -> String {
    let path = argv.split(' ').next().unwrap();
    format!("{{ path={path} ; argv[]={argv} ; ignore_errors=no ; start_time=[Fri 2026-12-25 00:07:43 CET] ; stop_time=[n/a] ; pid=4242 ; code=(null) ; status=0/0 }}")
}

const LONG: &str = "It may work on a drive for a long time, and the PC can be slower until it is done.";
const REACH: &str = "Other PCs may be able to reach it while it runs.";

#[test]
fn what_may_keep_a_drive_busy_for_long_says_so_before() {
    let job = |id: &str, argv: &str| alone(true, id, &[("Type", "oneshot"), ("TriggeredBy", "example.timer"), ("ExecStart", &runs(argv))]);
    assert_eq!(warned(job("btrfs-scrub@-.service", "/usr/bin/btrfs scrub start -B /")), format!("It does one job and ends, and a clock starts it at set times. Starting it does that job now. {LONG}"));
    // Its command tells, whatever the owner called it; its name tells when the command is a program nobody knows.
    #[rustfmt::skip]
    let long = [("example-monthly.service", "/usr/bin/btrfs balance start -dusage=50 /"), ("example-night.service", "/usr/bin/updatedb"), ("example-night.service", "/usr/bin/borg create /mnt/example::now /home"), ("example-night.service", "/usr/bin/restic backup /home"),
        ("example-night.service", "/bin/sh -c sleep 60; exec /usr/bin/zpool scrub tank"), ("borgmatic.service", "/usr/bin/systemd-inhibit --who=x --why=y /usr/bin/borgmatic --verbosity -2"), ("example-night.service", "/usr/bin/nice -n 19 /usr/bin/fsck.ext4 -n /dev/sdb1"),
        ("btrfs-balance.service", "/usr/share/btrfsmaintenance/btrfs-balance.sh"), ("plocate-updatedb.service", ""), ("mdcheck_start.service", "/usr/share/mdadm/mdcheck --duration 6 hours")];
    for (id, argv) in long {
        assert!(warned(job(id, argv)).contains(LONG), "{id} {argv}");
    }
    // Never a guess: another job of the same program, a word in its settings, a script or a name nobody knows.
    for (id, argv) in [("example-night.service", "/usr/bin/btrfs device stats /"), ("example-night.service", "/usr/bin/zpool import tank"), ("example-night.service", "/usr/bin/example --skip borg scrub"), ("example-backup.service", "/usr/local/bin/night.sh"), ("fstrim.service", "/usr/bin/fstrim --all"), ("xfs_scrub_fail@example.service", "/usr/lib/xfsprogs/xfs_scrub_fail example")] {
        assert!(!warned(job(id, argv)).contains("long time"), "{id} {argv}");
    }
    // Several commands: any of them.
    let two = format!("{}\nExecStart={}", runs("/usr/bin/btrfs scrub start -B /"), runs("/usr/bin/true"));
    assert_eq!(warned(alone(true, "example-night.service", &[("ExecStart", &two)])), LONG);
}

#[test]
fn what_other_pcs_may_reach_says_so_before() {
    for id in ["sshd.service", "ssh.service", "smb.service", "smbd.service", "nfs-server.service", "vsftpd.service", "nginx.service", "xrdp.service"] {
        assert_eq!(warned(alone(true, id, &[])), REACH, "{id}");
    }
    assert_eq!(warned(alone(false, "example-remote.service", &[("ExecStart", &runs("/usr/bin/sshd -D -p 2222"))])), REACH);
    assert_eq!(alone(false, "example-tunnel.service", &[("ExecStart", &runs("/usr/bin/ssh -N -L 9000:127.0.0.1:9000 lumen-desk"))]), May::Yes, "that one goes out");
    let socket = |listen: &str, behind: &str, argv: &str| may(&unit(true, "example.socket", &[("Listen", listen), ("Triggers", behind)]), &[&unit(true, behind, &[("ExecStart", &runs(argv)), ("TriggeredBy", "example.socket")])], &Around::default());
    for open in ["[::]:22 (Stream)", "0.0.0.0:69 (Datagram)", "192.0.2.7:80 (Stream)", "[fe80::1%eth0]:80 (Stream)", "/run/example.sock (Stream)\nListen=[::]:9090 (Stream)", "[::]:9090 (Stream)\nListen=/run/example.sock (Stream)"] {
        assert_eq!(warned(socket(open, "example.service", "/usr/bin/example")), REACH, "{open}");
    }
    // Only programs on this PC can reach these, whatever answers there. An unknown one is not guessed about.
    for near in ["/run/ssh-unix-local/socket (Stream)", "127.0.0.1:631 (Stream)", "[::1]:631 (Stream)", "@example (Stream)", "vsock::22 (Stream)", "kobject-uevent 1 (Netlink)", ""] {
        assert_eq!(socket(near, "example.service", "/usr/bin/sshd -i"), May::Yes, "{near}");
    }
    assert_eq!(alone(true, "example@1.service", &[("TriggeredBy", "example.socket"), ("ExecStart", &runs("/usr/bin/sshd -i"))]), May::Yes, "its socket decides");
}

#[test]
fn what_comes_along_or_is_set_off_is_said_by_its_name() {
    let scrub = unit(true, "btrfs-scrub@-.service", &[("Description", "Btrfs scrub on /"), ("Type", "oneshot"), ("ExecStart", &runs("/usr/bin/btrfs scrub start -B /"))]);
    let clock = may(&unit(true, "btrfs-scrub@-.timer", &[("Triggers", "btrfs-scrub@-.service")]), &[&scrub], &Around::default());
    assert_eq!(warned(clock), "It may start “Btrfs scrub on /” right away. That may work on a drive for a long time, and the PC can be slower until it is done.");
    let with = Around { with: vec![unit(true, "smb.service", &[("Description", "Example file sharing")]), unit(true, "example.socket", &[("Listen", "[::]:9090 (Stream)")])], ..Default::default() };
    assert_eq!(warned(may(&unit(true, "example-sync.service", &[]), &[], &with)), "“Example file sharing” comes with it. Other PCs may be able to reach that while it runs. “example” comes with it. Other PCs may be able to reach that while it runs.");
}

#[test]
fn the_question_is_the_same_when_only_the_times_of_the_last_run_changed() {
    let r = Rig::new();
    let m = Manager::with(&[("example-night.service", &[("ExecStart", &runs("/usr/bin/updatedb"))])]).then(&[UP], "example-night.service");
    let q = r.ask(&m, "user", "example-night.service").unwrap();
    assert_eq!(q.warning.as_deref(), Some(LONG));
    let later = m.now.lock().unwrap()["example-night.service"].replace("pid=4242", "pid=5555");
    m.now.lock().unwrap().insert("example-night.service".into(), later);
    assert!(r.start(&m, &q.token).is_ok());
}

#[test]
fn lengths_of_time_and_too_many_starts() {
    assert_eq!(span_us("10s"), Some(10_000_000));
    assert_eq!(span_us("1min 30s"), Some(90_000_000));
    assert_eq!(span_us("500ms"), Some(500_000));
    assert_eq!(span_us("infinity"), None);
    assert_eq!(span_us(""), None);
    let u = |limit: &str, result: &str| unit(false, "example.service", &[("Result", result), ("StartLimitIntervalUSec", limit), ("StateChangeTimestampMonotonic", "5000000")]);
    assert!(held_back(&u("10s", "start-limit-hit"), 6_000_000));
    assert!(!held_back(&u("10s", "start-limit-hit"), 15_000_000));
    assert!(held_back(&u("infinity", "start-limit-hit"), 15_000_000));
    assert!(!held_back(&u("infinity", "exit-code"), 6_000_000));
}

#[test]
fn names_are_one_argument_and_nothing_else() {
    for ok in ["example-sync.service", "a@b.service", "dev-disk-by\\x2duuid.mount", "dbus-:1.2-x@0.service"] {
        assert!(valid_name(ok), "{ok}");
    }
    for bad in ["", "example", "--all.service", "-H.service", "a b.service", "a\n.service", "a/b.service", "*.service", "a?.service", "[a].service", "é.service", ".service", "a.service;x", &format!("{}.service", "a".repeat(260))] {
        assert!(!valid_name(bad), "{bad:?}");
    }
}

/// A service manager with made-up units: what each looks like now, and what it looks like at each look after a start.
#[derive(Default)]
struct Manager {
    now: Mutex<HashMap<String, String>>,
    after: Vec<String>,
    looks: AtomicUsize,
    started: Mutex<Option<String>>,
    calls: Mutex<Vec<String>>,
    prompt: i32,
    /// What the password window for the start itself answers, when it is another one than for the step before it.
    second: Option<i32>,
    said: &'static str,
    log: String,
    stays_listed: bool,
}

impl Manager {
    fn with(units: &[(&str, &[(&str, &str)])]) -> Manager {
        Manager { now: Mutex::new(units.iter().map(|(id, more)| (id.to_string(), text(id, more))).collect()), stays_listed: true, ..Default::default() }
    }
    fn then(mut self, looks: &[&[(&str, &str)]], id: &str) -> Manager {
        self.after = looks.iter().map(|m| text(id, m)).collect();
        self
    }
    fn acted(&self) -> Vec<String> {
        self.calls.lock().unwrap().iter().filter(|c| !c.contains(" show ") && !c.contains("--failed ") && !c.starts_with("journalctl")).cloned().collect()
    }
}

impl Runner for Manager {
    fn run(&self, argv: &[String]) -> io::Result<Output> {
        self.calls.lock().unwrap().push(argv.join(" "));
        let out = |status, stdout: String, err: &str| Ok(Output { status, stdout: stdout.into_bytes(), stderr: err.as_bytes().to_vec() });
        let has = |w: &str| argv.iter().any(|a| a == w);
        let names = || argv.iter().skip_while(|a| *a != "--").skip(1).cloned().collect::<Vec<_>>();
        let asked = || names().into_iter().flat_map(|n| if n == "*" { self.now.lock().unwrap().keys().cloned().collect() } else { vec![n] }).collect::<Vec<_>>();
        if argv[0] == "journalctl" {
            return out(0, self.log.clone(), "");
        }
        if has("--failed") {
            let user = has("--user");
            let rows: Vec<String> = self.now.lock().unwrap().iter().filter(|(_, t)| t.contains("ActiveState=failed") && self.stays_listed && user != t.contains("Scope=system")).map(|(n, _)| format!("{{\"unit\":\"{n}\",\"description\":\"x\"}}")).collect();
            return out(0, format!("[{}]", rows.join(",")), "");
        }
        if has("show") {
            let blocks: Vec<String> = asked()
                .iter()
                .map(|n| {
                    if self.started.lock().unwrap().as_ref() == Some(n) && !self.after.is_empty() {
                        let i = self.looks.fetch_add(1, Ordering::SeqCst).min(self.after.len() - 1);
                        return self.after[i].clone();
                    }
                    self.now.lock().unwrap().get(n).cloned().unwrap_or_else(|| text(n, &[("LoadState", "not-found"), ("ActiveState", "inactive")]))
                })
                .collect();
            return out(0, blocks.join("\n"), "");
        }
        let status = self.second.filter(|_| has("start")).unwrap_or(self.prompt);
        if status != 0 {
            return out(status, String::new(), self.said);
        }
        if has("reset-failed") {
            for n in names() {
                let mut now = self.now.lock().unwrap();
                let t = now[&n].replace("ActiveState=failed", "ActiveState=inactive").replace("Result=start-limit-hit", "Result=success").replace("StateChangeTimestampMonotonic=1000", "StateChangeTimestampMonotonic=1500");
                now.insert(n, t);
            }
        }
        if has("start") {
            *self.started.lock().unwrap() = names().pop();
        }
        out(0, String::new(), "")
    }
    fn stream(&self, _: &[String]) -> io::Result<StreamHandle> {
        unreachable!()
    }
}

fn looked(r: &dyn Runner) -> Vec<Row> {
    Again::new(PromptGate::new()).look(r, Path::new("/nowhere"))
}

struct Rig {
    dir: tempfile::TempDir,
    again: Again,
}
impl Rig {
    fn new() -> Rig {
        Rig { dir: tempfile::tempdir().unwrap(), again: Again::new(PromptGate::new()) }
    }
    fn ask(&self, m: &Manager, scope: &str, name: &str) -> Result<Question, String> {
        self.again.ask(scope, name, m, self.dir.path())
    }
    fn start(&self, m: &Manager, token: &str) -> Result<Answer, String> {
        self.again.start(token, m, self.dir.path(), &Paths::under(self.dir.path()), &|| {})
    }
    fn log(&self) -> Vec<ActionEntry> {
        std::fs::read_to_string(self.dir.path().join(".local/state/lunaris/actions.log")).unwrap_or_default().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }
}

const UP: &[(&str, &str)] = &[("ActiveState", "active"), ("SubState", "running"), ("InvocationID", "b2"), ("Result", "success"), ("StateChangeTimestampMonotonic", "2000")];
const BAD: &[(&str, &str)] = &[("ActiveState", "failed"), ("InvocationID", "b2"), ("StateChangeTimestampMonotonic", "3000")];

fn go(looks: &[&[(&str, &str)]]) -> (Answer, Vec<ActionEntry>, Vec<String>) {
    let r = Rig::new();
    let m = Manager::with(&[("example-sync.service", &[("Description", "Example sync job")])]).then(looks, "example-sync.service");
    let q = r.ask(&m, "user", "example-sync.service").unwrap();
    let a = r.start(&m, &q.token).unwrap();
    (a, r.log(), m.acted())
}

#[test]
fn the_list_says_for_each_one_whether_it_may_be_started() {
    let m = Manager::with(&[("example-sync.service", &[]), ("sddm.service", &[("Scope", "system")])]);
    let rows = looked(&m);
    assert_eq!(rows.iter().map(|r| (r.scope, r.name.as_str(), r.offer)).collect::<Vec<_>>(), [("system", "sddm.service", false), ("user", "example-sync.service", true)]);
    assert!(rows[0].why_not.as_ref().unwrap().contains("session") && rows[1].why_not.is_none());
    assert!(m.acted().is_empty(), "looking starts nothing");
    assert!(looked(&crate::runner::FakeRunner::new()).is_empty());
}

#[test]
fn a_watcher_says_that_the_service_behind_it_was_started_too_often() {
    let m = Manager::with(&[
        ("example-list.path", &[("Result", "unit-start-limit-hit"), ("Triggers", "example-list.service")]),
        ("example-list.service", &[("Description", "Example list"), ("Result", "start-limit-hit"), ("Type", "oneshot"), ("TriggeredBy", "example-list.path"), ("ExecMainCode", "1"), ("ExecMainStatus", "0"), ("StartLimitIntervalUSec", "infinity")]),
    ]);
    let rows = looked(&m);
    let note = |n: &str| rows.iter().find(|r| r.name == n).unwrap().note.clone().unwrap();
    assert!(note("example-list.path").starts_with("It watches a file or folder and starts “Example list”. That one was started too often"));
    assert_eq!(note("example-list.service"), "It was started too often in a short time, so the system stopped trying. Its last run itself ended without an error. What starts it by itself (example-list.path) has failed too. Until that one is started again as well, it does not run by itself.");
    let r = Rig::new();
    let q = r.ask(&m, "user", "example-list.service").unwrap();
    assert!(q.reset && q.prompts == 0 && q.warning.is_some());
    assert_eq!(q.commands, ["systemctl --user reset-failed -- example-list.service", "systemctl --user --no-block start -- example-list.service"]);
    assert!(m.acted().is_empty(), "asking starts nothing");
    r.start(&m, &q.token).unwrap();
    assert_eq!(m.acted(), q.commands);
}

#[test]
fn it_tells_the_truth_about_how_it_went() {
    let (a, log, ran) = go(&[&[("Job", "77")], UP]);
    assert_eq!((a.went, a.text.as_str(), a.line), (Went::Running, "It is running again.", None));
    assert_eq!(ran, ["systemctl --user --no-block start -- example-sync.service"]);
    assert_eq!(log.iter().map(|e| (e.action.as_str(), e.target.as_str(), e.ok, e.message.as_str())).collect::<Vec<_>>(), [
        ("service-start", "Example sync job (example-sync.service)", true, ASKED),
        ("service-start", "Example sync job (example-sync.service)", true, "It is running again."),
    ]);
    // Up for a moment, then down: that is not "running".
    let (a, log, _) = go(&[UP, UP, UP, BAD]);
    assert_eq!(a.went, Went::FailedAgain);
    assert!(!log[1].ok);
    let with = |more: &[(&'static str, &'static str)]| [UP, more].concat();
    assert_eq!(go(&[&with(&[("ActiveState", "inactive")])]).0.went, Went::Finished);
    assert_eq!(go(&[&with(&[("SubState", "exited")])]).0.went, Went::Finished);
    assert_eq!(go(&[&with(&[("ActiveState", "activating"), ("SubState", "start")])]).0.went, Went::Starting);
    assert_eq!(go(&[&[("Job", "77")]]).0.went, Went::Starting);
    let a = go(&[UP, &with(&[("ActiveState", "activating"), ("SubState", "auto-restart")]), &with(&[("NRestarts", "1")]), &with(&[("NRestarts", "2")]), &with(&[("NRestarts", "3")]), &with(&[("ActiveState", "activating"), ("SubState", "auto-restart"), ("NRestarts", "3")])]).0;
    assert_eq!((a.went, a.text.as_str()), (Went::FailedAgain, "It failed again, and the system keeps trying."));
    // Nothing about it changed: the start never reached it.
    assert_eq!(go(&[&[]]).0.went, Went::Blocked);
    assert_eq!(go(&[&[("ActiveState", "inactive"), ("Result", "success")]]).0.went, Went::Blocked);
    // A condition that is not met: the unit stays as it was, and that is "failed".
    for state in ["inactive", "failed"] {
        let (a, log, _) = go(&[&[("ActiveState", state), ("ConditionResult", "no"), ("ConditionTimestampMonotonic", "9")]]);
        assert_eq!((a.went, a.text.as_str()), (Went::LeftOut, "The system did not start it, because a condition in its settings is not met right now."), "{state}");
        assert!(!log[1].ok);
    }
    // One that was not met at an earlier try says nothing about this one.
    assert_eq!(go(&[&[("ConditionResult", "no")]]).0.went, Went::Blocked);
}

#[test]
fn a_failure_comes_with_the_last_line_that_says_something() {
    let line = |t: u64, source: &str, msg: &str| format!("{{\"__REALTIME_TIMESTAMP\":\"{t}\",\"SYSLOG_IDENTIFIER\":\"{source}\",\"MESSAGE\":{}}}\n", serde_json::to_string(msg).unwrap());
    let later = 9_000_000_000_000_000u64;
    let r = Rig::new();
    let run = |log: String| {
        let m = Manager { log, ..Manager::with(&[("example-sync.service", &[])]).then(&[BAD], "example-sync.service") };
        let q = r.ask(&m, "user", "example-sync.service").unwrap();
        r.start(&m, &q.token).unwrap().line
    };
    let ended = line(later + 2, "systemd", "example-sync.service: Main process exited, code=exited, status=1/FAILURE") + &line(later + 3, "systemd", "example-sync.service: Failed with result 'exit-code'.");
    assert_eq!(run(line(5, "example-sync", "from long ago") + &line(later, "example-sync", "cannot open\u{1b}[0m\n the list") + &ended).as_deref(), Some("cannot open [0m the list"));
    assert_eq!(run(line(5, "example-sync", "from long ago") + &ended).as_deref(), Some("example-sync.service: Main process exited, code=exited, status=1/FAILURE"));
    assert_eq!(run(String::new()), None);
}

#[test]
fn only_what_was_asked_and_is_still_so_is_started() {
    let r = Rig::new();
    let m = Manager::with(&[("example-sync.service", &[])]);
    assert_eq!(r.start(&m, "not-a-token"), Err(EXPIRED.into()));
    for (scope, name) in [("user", "other.service"), ("system", "example-sync.service"), ("root", "example-sync.service"), ("user", "--now")] {
        assert_eq!(r.ask(&m, scope, name).unwrap_err(), GONE, "{scope} {name}");
    }
    let q = r.ask(&m, "user", "example-sync.service").unwrap();
    let up = Manager { stays_listed: false, ..Manager::with(&[("example-sync.service", UP)]) };
    assert_eq!(r.start(&up, &q.token), Err(GONE.into()));
    assert_eq!(r.start(&m, &q.token), Err(EXPIRED.into()), "a question is answered once");
    let q = r.ask(&m, "user", "example-sync.service").unwrap();
    let changed = Manager::with(&[("example-sync.service", &[("Type", "oneshot")])]);
    assert_eq!(r.start(&changed, &q.token), Err(CHANGED.into()));
    let q = r.ask(&m, "user", "example-sync.service").unwrap();
    let worse = Manager::with(&[("example-sync.service", &[("FailureAction", "reboot")])]);
    assert!(r.start(&worse, &q.token).unwrap_err().contains("restarts or switches off"));
    assert!([&up, &m, &changed, &worse].iter().all(|m| m.acted().is_empty()));
}

#[test]
fn one_of_the_system_asks_for_the_password_and_takes_the_gate() {
    let r = Rig::new();
    let system = |prompt: i32, said: &'static str| Manager { prompt, said, ..Manager::with(&[("example-sync.service", &[("Scope", "system")])]).then(&[UP], "example-sync.service") };
    let m = system(0, "");
    let q = r.ask(&m, "system", "example-sync.service").unwrap();
    assert_eq!((q.prompts, q.commands.clone()), (1, vec!["/usr/bin/pkexec /usr/bin/systemctl --no-block --no-ask-password start -- example-sync.service".to_string()]));
    let held = r.again.gate.try_begin(gate::CLEANUP).unwrap();
    assert_eq!(r.start(&m, &q.token), Err(gate::busy_text(gate::CLEANUP)));
    drop(held);
    assert!(m.acted().is_empty());
    for (code, said, went, text) in [(126, "", Went::PromptClosed, "The password window was closed, so nothing was started."), (127, "", Went::NoPassword, "The password was not accepted, or no password window could be shown, so nothing was started."), (1, "Failed to start example-sync.service: Unit is masked.\n", Went::Refused, "The system did not start it. Failed to start example-sync.service: Unit is masked.")] {
        let m = system(code, said);
        let q = r.ask(&m, "system", "example-sync.service").unwrap();
        let a = r.start(&m, &q.token).unwrap();
        assert_eq!((a.went, a.text.as_str()), (went, text));
        assert!(!r.log().last().unwrap().ok);
    }
    let q = r.ask(&m, "system", "example-sync.service").unwrap();
    let a = r.again.start(&q.token, &m, r.dir.path(), &Paths::under(r.dir.path()), &|| assert_eq!(r.again.gate.busy(), None, "free again during the look")).unwrap();
    assert_eq!(a.went, Went::Running);
    r.again.gate.set_closing();
    let q = r.ask(&m, "system", "example-sync.service").unwrap();
    assert_eq!(r.start(&m, &q.token), Err(crate::lifecycle::CLOSING.into()));
}

/// A made-up service with what it brings along, on a PC where the ordinary targets are on.
fn with_others(more: &[(&str, &str)], others: &[(&str, &[(&str, &str)])]) -> Manager {
    const ON: &[(&str, &str)] = &[("ActiveState", "active"), ("SubState", "active"), ("Requires", ""), ("Conflicts", "shutdown.target")];
    let every = [ON, &[("Wants", "example-early.service example-left-out.service")]].concat();
    let mut all: Vec<(&str, &[(&str, &str)])> = vec![
        ("basic.target", &every),
        ("shutdown.target", &[("ActiveState", "inactive"), ("Requires", ""), ("Conflicts", "")]),
        // Two that every start on this PC brings along: one that failed, one that its own conditions leave out each time.
        ("example-early.service", &[("Description", "Example early")]),
        ("example-left-out.service", &[("ActiveState", "inactive"), ("ConditionResult", "no"), ("ConditionTimestampMonotonic", "5"), ("Triggers", "example-never.service")]),
        ("example-never.service", &[("ActiveState", "inactive")]),
        ("example-sync.service", more),
    ];
    all.extend(others);
    Manager::with(&all)
}
fn off(more: &[(&'static str, &'static str)]) -> Vec<(&'static str, &'static str)> {
    [&[("ActiveState", "inactive"), ("Requires", ""), ("Conflicts", "")], more].concat()
}
fn on(more: &[(&'static str, &'static str)]) -> Vec<(&'static str, &'static str)> {
    [&[("ActiveState", "active"), ("Requires", ""), ("Conflicts", "")], more].concat()
}

#[test]
fn the_question_names_whatever_else_is_started() {
    let r = Rig::new();
    let q = |m: &Manager| r.ask(m, "user", "example-sync.service");
    let m = with_others(
        &[("Wants", "example-helper.service example-up.service example-group.target"), ("Requires", "basic.target data.mount"), ("OnSuccess", "example-after.service"), ("OnFailure", "example-mail.service")],
        &[
            ("example-helper.service", &off(&[("Description", "Example helper"), ("Upholds", "example-kept.service")])),
            ("example-kept.service", &off(&[])),
            // On already: it is not started, but what it wants is.
            ("example-up.service", &on(&[("Wants", "example-behind.service"), ("OnSuccess", "example-other.service")])),
            ("example-behind.service", &off(&[("Description", "Example behind"), ("OnSuccess", "example-later.service")])),
            ("example-group.target", &off(&[("Wants", "example-member.timer")])),
            ("example-member.timer", &off(&[("Triggers", "example-job.service")])),
            ("example-job.service", &off(&[])),
            ("data.mount", &off(&[("Description", "/data")])),
            ("example-after.service", &off(&[("Description", "Example afterwards"), ("Wants", "example-helper.service")])),
            ("example-later.service", &off(&[])),
            ("example-mail.service", &off(&[("Requires", "example-post.socket")])),
            ("example-post.socket", &off(&[])),
        ],
    );
    let mut q = q(&m).unwrap();
    [&mut q.along, &mut q.then, &mut q.on_failure].iter_mut().for_each(|l| l.sort());
    assert_eq!(q.along, ["/data (data.mount)", "Example behind (example-behind.service)", "Example early (example-early.service)", "Example helper (example-helper.service)", "example-job.service", "example-kept.service", "example-member.timer"]);
    assert_eq!(q.then, ["Example afterwards (example-after.service)", "example-later.service"]);
    assert_eq!(q.on_failure, ["example-mail.service", "example-post.socket"]);
    // An ordinary one has only what every start brings along.
    let plain = r.ask(&with_others(&[], &[]), "user", "example-sync.service").unwrap();
    assert_eq!((plain.along, plain.then, plain.on_failure, plain.warning), (vec!["Example early (example-early.service)".to_string()], vec![], vec![], None));
    assert!(m.acted().is_empty());
}

#[test]
fn whatever_would_be_stopped_keeps_the_button_away_and_is_named() {
    let no = |more: &[(&str, &str)], others: &[(&str, &[(&str, &str)])]| Rig::new().ask(&with_others(more, others), "user", "example-sync.service").unwrap_err();
    let (hall, guest) = (on(&[("Description", "Example hall"), ("RequiredBy", "example-guest.service")]), on(&[("ConsistsOf", "example-guests-guest.socket")]));
    let house: &[(&str, &[(&str, &str)])] = &[("example-hall.service", &hall), ("example-guest.service", &guest), ("example-guests-guest.socket", &on(&[])), ("example-helper.service", &off(&[("Conflicts", "example-hall.service")])), ("example-up.service", &on(&[("ConflictedBy", "example-hall.service")]))];
    let said = "Starting it would stop something that runs now: Example hall (example-hall.service), example-guest.service, example-guests-guest.socket.";
    assert_eq!(no(&[("Conflicts", "example-hall.service")], house), said);
    assert_eq!(no(&[("ConflictedBy", "example-hall.service")], house), said);
    // Through one that comes along, also when that one is on already; and through what a failure starts.
    assert_eq!(no(&[("Wants", "example-helper.service")], house), said);
    assert_eq!(no(&[("Wants", "example-up.service")], house), said);
    assert_eq!(no(&[("OnFailure", "example-helper.service")], house), said);
    // One that is wanted but not there, or switched off for good, is never started, so nothing makes room for it.
    for state in ["not-found", "masked"] {
        let gone = off(&[("LoadState", state), ("ConflictedBy", "example-hall.service"), ("Wants", "sddm.service")]);
        let q = Rig::new().ask(&with_others(&[("Wants", "example-gone.service")], &[("example-gone.service", &gone), ("example-hall.service", &hall)]), "user", "example-sync.service").unwrap();
        assert!(!q.along.iter().any(|x| x.contains("gone")), "{state}");
    }
    // One that is off is not stopped.
    let quiet = off(&[]);
    assert!(Rig::new().ask(&with_others(&[("Conflicts", "example-hall.service")], &[("example-hall.service", &quiet)]), "user", "example-sync.service").is_ok());
}

#[test]
fn what_comes_along_is_judged_too() {
    let no = |more: &[(&str, &str)], others: &[(&str, &[(&str, &str)])]| Rig::new().ask(&with_others(more, others), "user", "example-sync.service").unwrap_err();
    assert!(no(&[("OnSuccess", "systemd-suspend.service")], &[("systemd-suspend.service", &off(&[]))]).contains("sleep"));
    assert!(no(&[("Wants", "example-a.service")], &[("example-a.service", &off(&[("Wants", "sddm.service")])), ("sddm.service", &off(&[]))]).contains("end your session"));
    assert!(no(&[("Wants", "example-a.service")], &[("example-a.service", &off(&[("Wants", "sleep.target")])), ("sleep.target", &off(&[]))]).contains("sleep"));
    assert!(no(&[("Wants", "example-a.target")], &[("example-a.target", &off(&[("Wants", "rescue.target")])), ("rescue.target", &off(&[]))]).contains("another state"));
    assert!(no(&[("OnFailure", "example-a.service"), ("OnFailureJobMode", "isolate")], &[("example-a.service", &off(&[]))]).contains("another state"));
    assert!(no(&[("OnSuccess", "example-a.service"), ("OnSuccesJobMode", "isolate")], &[("example-a.service", &off(&[]))]).contains("another state"));
    // A name Lunaris will not even ask about: then it does not know everything.
    assert!(no(&[("Wants", "odd!name.service")], &[]).contains("could not see everything"));
    let many: Vec<String> = (0..13).map(|i| format!("example-{i}.service")).collect();
    let list = many.join(" ");
    let quiet = off(&[]);
    let others: Vec<(&str, &[(&str, &str)])> = many.iter().map(|n| (n.as_str(), &quiet[..])).collect();
    assert!(no(&[("Wants", &list)], &others).contains("start 13 other things"));
    let q = Rig::new().ask(&with_others(&[("Wants", "nordvpnd-killswitch.service example-prune.service")], &[("nordvpnd-killswitch.service", &quiet), ("example-prune.service", &quiet)]), "user", "example-sync.service").unwrap();
    let w = q.warning.unwrap();
    assert!(w.contains("may stay offline") && w.contains("“example-prune” comes with it. Going by its name that cleans up"), "{w}");
}

#[test]
fn a_start_that_would_set_off_more_than_was_asked_is_not_made() {
    let r = Rig::new();
    let quiet = off(&[]);
    let helper: &[(&str, &[(&str, &str)])] = &[("example-helper.service", &quiet)];
    let plain = || with_others(&[], helper);
    let more = with_others(&[("Wants", "example-helper.service")], helper);
    let q = r.ask(&plain(), "user", "example-sync.service").unwrap();
    assert_eq!(r.start(&more, &q.token), Err(CHANGED.into()));
    assert!(more.acted().is_empty());
    // Less than was asked is fine: the helper came up by itself.
    let q = r.ask(&more, "user", "example-sync.service").unwrap();
    assert!(r.start(&plain().then(&[UP], "example-sync.service"), &q.token).is_ok());
}

#[test]
fn a_service_whose_mark_was_cleared_is_not_lost_when_the_start_does_not_follow() {
    const LIMIT: &[(&str, &str)] = &[("Scope", "system"), ("Description", "Example sync job"), ("Result", "start-limit-hit"), ("StartLimitIntervalUSec", "infinity")];
    let r = Rig::new();
    let at = Path::new("/nowhere");
    let m = Manager { second: Some(126), ..Manager::with(&[("example-sync.service", LIMIT)]) };
    let q = r.ask(&m, "system", "example-sync.service").unwrap();
    assert_eq!((q.reset, q.prompts), (true, 2));
    let a = r.start(&m, &q.token).unwrap();
    assert_eq!((a.went, a.text.as_str()), (Went::PromptClosed, "The password window was closed, so it was not started. The mark that held it back is cleared, but it is still off."));
    assert!(!r.log().last().unwrap().ok);
    // The system's own list has lost it; Lunaris has not, however often the page is opened.
    for _ in 0..2 {
        let rows = r.again.look(&m, at);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].title.as_str(), rows[0].cleared, rows[0].offer), ("Example sync job", true, true));
        assert!(rows[0].note.as_ref().unwrap().contains("still off"));
    }
    assert!(r.again.look(&Manager::default(), at).is_empty(), "a unit that is gone is not shown");
    // Put out of the system's memory without its mark, it comes back without a last run.
    let r = Rig::new();
    let m = Manager { second: Some(126), ..Manager::with(&[("example-sync.service", LIMIT)]) };
    let q = r.ask(&m, "system", "example-sync.service").unwrap();
    r.start(&m, &q.token).unwrap();
    const BLANK: &[(&str, &str)] = &[("Scope", "system"), ("ActiveState", "inactive"), ("Result", "success"), ("InvocationID", ""), ("StateChangeTimestampMonotonic", "0")];
    let m = Manager::with(&[("example-sync.service", BLANK)]).then(&[BLANK], "example-sync.service");
    assert!(r.again.look(&m, at)[0].cleared);
    let q = r.ask(&m, "system", "example-sync.service").unwrap();
    let a = r.start(&m, &q.token).unwrap();
    assert_eq!((a.went, a.text.as_str()), (Went::NotSeen, "The system was asked to start it, but Lunaris could not see how that went."));
    assert!(!r.log().last().unwrap().ok);
    // One password is enough now, and when it runs it is not remembered any more.
    let m = Manager { second: Some(127), ..Manager::with(&[("example-sync.service", LIMIT)]) };
    let q = r.ask(&m, "system", "example-sync.service").unwrap();
    assert!(r.start(&m, &q.token).unwrap().text.ends_with("so it was not started. The mark that held it back is cleared, but it is still off."));
    let m = Manager { second: None, now: Mutex::new(m.now.lock().unwrap().clone()), ..Default::default() }.then(&[UP], "example-sync.service");
    let q = r.ask(&m, "system", "example-sync.service").unwrap();
    assert_eq!((q.reset, q.prompts), (false, 1));
    assert_eq!(r.start(&m, &q.token).unwrap().went, Went::Running);
    assert!(r.again.look(&m, at).is_empty() && lock(&r.again.cleared).is_empty());
    assert_eq!(r.ask(&m, "system", "example-sync.service").unwrap_err(), GONE);
    // The same when the start itself does nothing: a condition, or something it needs.
    let r = Rig::new();
    let m = Manager::with(&[("example-sync.service", LIMIT)]).then(&[&[("Scope", "system"), ("ActiveState", "inactive"), ("ConditionResult", "no"), ("ConditionTimestampMonotonic", "9")]], "example-sync.service");
    let q = r.ask(&m, "system", "example-sync.service").unwrap();
    assert_eq!(r.start(&m, &q.token).unwrap().text, format!("{NOT_MET} {STILL_OFF}"));
    assert!(r.again.look(&m, at)[0].cleared);
}

/// Looks at this PC's own failed services and what Lunaris would say of them; starts nothing.
#[test]
#[ignore]
fn on_this_computer() {
    let r = crate::runner::RealRunner;
    for row in Again::new(PromptGate::new()).look(&r, Path::new("/")) {
        println!("{row:#?}");
        if row.offer {
            println!("{:#?}", Again::new(PromptGate::new()).ask(row.scope, &row.name, &r, Path::new("/")).map(|q| Question { token: String::new(), ..q }));
        }
    }
    // Every unit there is a settings file for or that is loaded, a template with a made-up name after its `@`.
    for system in [true, false] {
        let lines = |verb: &str| {
            let argv: Vec<String> = systemctl(system, &[verb, "--all", "--plain", "--no-legend", "--no-pager"], &[]).into_iter().filter(|a| a != "--").collect();
            String::from_utf8_lossy(&r.run_c_timeout(&argv, QUERY).unwrap().stdout).lines().filter_map(|l| l.split_whitespace().next()).map(|n| n.replace("@.", "@example.")).collect::<Vec<_>>()
        };
        let mut names: Vec<String> = lines("list-units").into_iter().chain(lines("list-unit-files")).filter(|n| valid_name(n) && [".service", ".timer", ".path", ".socket"].iter().any(|k| n.ends_with(k))).collect();
        names.sort();
        names.dedup();
        for f in facts(&r, Path::new("/"), system, &names).unwrap() {
            println!("UNIT\t{}\t{}\t{}\t{:?}\t{:?}", word(system), f.unit.get("Id"), f.unit.title(), f.may, f.goes_with.0);
        }
    }
}
