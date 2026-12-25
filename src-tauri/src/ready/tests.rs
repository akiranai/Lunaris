use super::*;

const GB: u64 = 1_000_000_000;

fn kinds(v: &[Finding]) -> Vec<&'static str> {
    v.iter().map(|x| x.kind).collect()
}

fn drive(used: f64, limit: Option<f64>) -> Option<DriveSpace> {
    Some(DriveSpace { used_pct: used, free_bytes: ((100.0 - used) * 1e10) as u64, limit_pct: limit })
}

#[test]
fn findings_table() {
    // (name, snapshot, expected kinds in order)
    let table: Vec<(&str, Snapshot, Vec<&str>)> = vec![
        ("nothing at all is all clear", Snapshot::default(), vec![]),
        ("calm machine, small programs", Snapshot { top_mem: vec![("Firefox".into(), 1_900 * 1_000_000)], top_cpu: vec![("Firefox".into(), 14.9)], pressure: Some(Level::None), main_drive: drive(80.0, Some(90.0)), hottest: Some(("processor".into(), 69.9)), ..Default::default() }, vec![]),
        ("some pressure is not mentioned", Snapshot { pressure: Some(Level::Some), ..Default::default() }, vec![]),
        ("real pressure", Snapshot { pressure: Some(Level::Real), ..Default::default() }, vec!["pressure"]),
        ("a home scan", Snapshot { jobs: vec![Job::HomeScan], ..Default::default() }, vec!["job_scan"]),
        ("scan, duplicate check, update check in that order", Snapshot { jobs: vec![Job::HomeScan, Job::Duplicates, Job::UpdateCheck], ..Default::default() }, vec!["job_scan", "job_dupes", "job_updates"]),
        ("a busy build runner", Snapshot { runners: vec![("example-runner".into(), 40.0)], ..Default::default() }, vec!["runner"]),
        ("drive over the owner's level", Snapshot { main_drive: drive(91.0, Some(90.0)), ..Default::default() }, vec!["drive_full"]),
        ("drive exactly at the level is not over it", Snapshot { main_drive: drive(90.0, Some(90.0)), ..Default::default() }, vec![]),
        ("drive alert switched off: never mentioned", Snapshot { main_drive: drive(99.0, None), ..Default::default() }, vec![]),
        ("a hot part", Snapshot { hottest: Some(("graphics card".into(), 70.0)), ..Default::default() }, vec!["hot"]),
        ("a busy and a big program", Snapshot { top_cpu: vec![("Encoder".into(), 15.0)], top_mem: vec![("Browser".into(), 2 * GB + 200_000_000)], ..Default::default() }, vec!["busy_program", "big_program"]),
        (
            "everything at once keeps the order",
            Snapshot { top_mem: vec![("A".into(), 3 * GB)], top_cpu: vec![("B".into(), 50.0)], pressure: Some(Level::Real), jobs: vec![Job::HomeScan], runners: vec![("r".into(), 9.0)], main_drive: drive(95.0, Some(90.0)), hottest: Some(("processor".into(), 80.0)) },
            vec!["pressure", "job_scan", "runner", "drive_full", "hot", "busy_program", "big_program"],
        ),
    ];
    for (why, snap, want) in table {
        assert_eq!(kinds(&check(&snap)), want, "{why}");
    }
}

#[test]
fn at_most_three_programs_per_kind_and_each_finding_has_plain_text_and_a_known_page() {
    let many: Vec<(String, f32)> = (0..6).map(|i| (format!("P{i}"), 30.0 - i as f32)).collect();
    let mems: Vec<(String, u64)> = (0..6).map(|i| (format!("M{i}"), (9 - i) * GB)).collect();
    let out = check(&Snapshot { top_cpu: many, top_mem: mems, pressure: Some(Level::Real), jobs: vec![Job::DriveScan], runners: vec![("r".into(), 7.0)], main_drive: drive(99.0, Some(90.0)), hottest: Some(("drive".into(), 75.0)) });
    assert_eq!(out.iter().filter(|x| x.kind == "busy_program").count(), 3);
    assert_eq!(out.iter().filter(|x| x.kind == "big_program").count(), 3);
    let pages = ["overview", "storage", "apps", "startup", "cleanup", "tools"];
    for x in &out {
        assert!(pages.contains(&x.page), "{x:?}");
        assert!(x.text.ends_with('.') && x.text.len() > 15, "{x:?}");
        assert!(!x.text.contains("psi") && !x.text.to_lowercase().contains("cgroup"), "no jargon: {x:?}");
    }
    assert_eq!(out.iter().find(|x| x.kind == "busy_program").unwrap().text, "P0 is using 30% of the processor.");
    assert_eq!(out.iter().find(|x| x.kind == "big_program").unwrap().text, "M0 is holding 8.38 GB of memory.");
    assert_eq!(lines(&out).len(), out.len());
}

#[test]
fn the_runner_unit_comes_from_the_cgroup_text() {
    let t = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/example-runner@a1.service\n";
    assert_eq!(runner_unit_in_cgroup(t).as_deref(), Some("example-runner"));
    assert_eq!(runner_unit_in_cgroup("0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-firefox.service\n"), None, "user@1000 is not a runner");
    assert_eq!(runner_unit_in_cgroup("0::/user.slice/user-1000.slice/session-2.scope\n"), None);
    assert_eq!(runner_unit_in_cgroup("0::/system.slice/Gitlab-Runner.service\n").as_deref(), Some("Gitlab-Runner"));
    assert_eq!(runner_unit_in_cgroup(""), None);
}

// ---- collecting from a /proc-shaped tree ----

fn put(root: &Path, (pid, ppid): (u32, u32), comm: &str, uid: u32, utime: u64, rss_pages: u64, cgroup: Option<&str>) {
    let d = root.join(pid.to_string());
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("stat"), format!("{pid} ({comm}) S {ppid} 0 0 0 0 0 0 0 0 0 {utime} 0 0 0 20 0 1 0 {pid}0 0 0\n")).unwrap();
    std::fs::write(d.join("status"), format!("Name:\t{comm}\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\n")).unwrap();
    std::fs::write(d.join("comm"), format!("{comm}\n")).unwrap();
    std::fs::write(d.join("statm"), format!("100 {rss_pages} 0 0 0 0 0\n")).unwrap();
    if let Some(c) = cgroup {
        std::fs::write(d.join("cgroup"), c).unwrap();
    }
}

#[test]
fn collect_finds_the_busy_the_big_and_the_runner_and_leaves_out_the_session_and_launchers() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    std::fs::write(r.join("stat"), "cpu  1000 0 0 9000 0 0 0 0 0 0\n").unwrap();
    // pid 1 is the manager; every program below hangs under it (so each is its own program).
    put(r, (1, 0), "systemd", 1000, 0, 10, None);
    put(r, (10, 1), "encoder", 1000, 100, 600_000, None); // 2.4 GB at 4 KiB pages
    put(r, (11, 1), "worker", 1000, 100, 1000, Some("0::/user.slice/user@1000.service/app.slice/example-runner@a1.service\n"));
    put(r, (12, 1), "Hyprland", 1000, 500, 1000, None); // the session: never named
    put(r, (13, 1), "steam", 1000, 300, 900_000, None); // a launcher: never named
    put(r, (14, 1), "other-user", 0, 900, 900_000, None);
    let wait = || {
        std::fs::write(r.join("stat"), "cpu  2000 0 0 18000 0 0 0 0 0 0\n").unwrap();
        for (pid, ut) in [(10, 3100u64), (11, 3100), (12, 1500), (13, 1300), (14, 1900)] {
            let p = r.join(pid.to_string()).join("stat");
            let t = std::fs::read_to_string(&p).unwrap();
            let mut w: Vec<String> = t.split(' ').map(String::from).collect();
            // utime is the 14th field of the stat line
            w[13] = ut.to_string();
            std::fs::write(&p, w.join(" ")).unwrap();
        }
    };
    let Programs { mem, cpu, runners } = programs(r, 1000, &Names::default(), Starting::No, &wait);
    // Other users' programs count too: heavy is heavy. The session and the launcher never do.
    assert_eq!(mem[0].0, "Other-user");
    assert_eq!(mem[1].0, "Encoder");
    assert!(mem[1].1 > 2 * GB);
    assert!(!mem.iter().any(|m| ["Hyprland", "Steam"].contains(&m.0.as_str())), "{mem:?}");
    assert_eq!(cpu[0].0, "Encoder");
    assert!(cpu[0].1 > 15.0, "{cpu:?}");
    assert!(!cpu.iter().any(|c| ["Hyprland", "Steam"].contains(&c.0.as_str())), "{cpu:?}");
    assert_eq!(runners.len(), 1);
    assert_eq!(runners[0].0, "example-runner");
    assert!(runners[0].1 > 5.0);
    assert!(!cpu.iter().any(|c| c.0 == "Worker"), "the runner is told once: {cpu:?}");
}

fn big(t: &procs::trees::Tree, starting: Starting) -> Vec<String> {
    programs(t.path(), 1000, &Names::default(), starting, &|| {}).mem.into_iter().filter(|m| m.1 >= MEM_BIG_BYTES).map(|m| m.0).collect()
}

#[test]
fn the_game_that_starts_and_its_launcher_are_not_in_its_own_way() {
    let t = procs::trees::Tree::load("steam-launcher");
    t.add("[6000] parent=1300 mem=3000\ncomm=encoder\nexe=/usr/bin/encoder\n");
    let p = programs(t.path(), 1000, &Names::default(), Starting::Game(Some(5040)), &|| {});
    let names: Vec<&str> = p.mem.iter().map(|m| m.0.as_str()).collect();
    assert_eq!(names[0], "Encoder", "{names:?}");
    assert!(!names.contains(&"Battle.net") && !names.contains(&"Quest"), "{names:?}");
    // Before a game, a game that already runs is what the owner should hear about.
    assert_eq!(big(&t, Starting::No), ["Quest", "Encoder"]);
}

#[test]
fn a_forgotten_game_is_told_when_another_one_starts() {
    let t = procs::trees::Tree::load("games-on-a-drive");
    // Skies starts; Seas was left running with almost 4 GB.
    assert_eq!(big(&t, Starting::Game(Some(6003))), ["Seas"]);
    assert_eq!(big(&t, Starting::No), ["Seas"]);
    assert_eq!(big(&t, Starting::Game(Some(6004))), [""; 0]);
    // The window names no process, or one that is gone: it may be Seas itself that starts.
    assert_eq!(big(&t, Starting::Game(None)), [""; 0]);
    assert_eq!(big(&t, Starting::Game(Some(99_999))), [""; 0]);
}

#[test]
fn what_is_written_down_names_no_script_and_no_document() {
    let t = procs::trees::Tree::of(
        "[10] parent=1300 mem=3000\ncomm=python3\nexe=/usr/bin/python3.14\nargs=python3 | /home/maren/tools/divorce_papers.py\n[11] parent=1300 mem=2900\ncomm=java\nexe=/usr/lib/jvm/x/bin/java\nargs=java | -jar | /home/maren/diary.jar\n\
         [12] parent=1300 mem=2800\ncomm=electron\nexe=/usr/lib/electron39/electron\nargs=electron | /home/maren/holt-letters\n[13] parent=1300 mem=2700\ncomm=notepad.exe\nexe=/usr/bin/wine64-preloader\nargs=notepad | C:\\users\\maren\\Love letter.txt\n",
    );
    assert_eq!(big(&t, Starting::Game(None)), ["Python script", "Java program", "Electron program", "Notepad"]);
    assert_eq!(big(&t, Starting::No)[..2], ["divorce_papers.py", "diary.jar"], "the screen may say which");
}

#[test]
fn collect_takes_the_pressure_the_drive_and_the_heat_from_the_sample() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("stat"), "cpu  1 0 0 1 0 0 0 0 0 0\n").unwrap();
    let mut s = crate::sample::Collector::new(crate::sample::testutil::fixture("sysroot-minimal"), vec![]).collect(1);
    s.mem.pressure_level = Level::Real;
    s.cpu.temp_c = Some(81.0);
    s.drives = vec![crate::sample::disks::Drive { mount: "/".into(), device: "d".into(), fs: "ext4".into(), total_bytes: 1000, used_bytes: 950, avail_bytes: 50, model: None, temp_c: Some(40.0), disk: None, disks: vec![] }];
    let snap = collect(&Known { sample: Some(&s), drive_limit_pct: Some(90.0), jobs: vec![Job::HomeScan], starting: Starting::No }, d.path(), 1000, &Names::default(), &|| {});
    assert_eq!(snap.pressure, Some(Level::Real));
    assert_eq!(snap.hottest, Some(("processor".into(), 81.0)));
    let m = snap.main_drive.clone().unwrap();
    assert_eq!((m.used_pct, m.free_bytes, m.limit_pct), (95.0, 50, Some(90.0)));
    assert_eq!(kinds(&check(&snap)), vec!["pressure", "job_scan", "drive_full", "hot"]);
    // No sample yet: only what the processes say.
    let none = collect(&Known { sample: None, drive_limit_pct: None, jobs: vec![], starting: Starting::No }, d.path(), 1000, &Names::default(), &|| {});
    assert!(none.pressure.is_none() && none.main_drive.is_none() && none.hottest.is_none());
}

#[test]
fn the_module_has_no_way_to_notify_show_or_sound() {
    let src = include_str!("../ready.rs");
    let code = src.split("#[cfg(test)]\nmod tests;").next().unwrap();
    for banned in ["notify", "Notifier", "deliver", "AlertHub", "pw-play", "AlertEvent", "send(", "show(", "emit(", "Command::new", "spawn("] {
        assert!(!code.lines().filter(|l| !l.trim_start().starts_with("//")).any(|l| l.contains(banned)), "the check must not use {banned}");
    }
}

#[test]
fn a_running_drive_conversion_is_named_with_its_page_and_the_pause_button() {
    let out = check(&Snapshot { jobs: vec![Job::Conversion { step: ConvStep::Copy, pct: Some(42) }], ..Default::default() });
    assert_eq!(kinds(&out), vec!["job_convert"]);
    let x = &out[0];
    assert_eq!((x.page, x.page_arg.as_deref(), x.action), ("tools", Some("convert"), Some("pause_conversion")));
    assert!(x.text.contains("copying your files") && x.text.contains("42%") && x.text.contains("load slower"), "{x:?}");
    let back = check(&Snapshot { jobs: vec![Job::Conversion { step: ConvStep::CopyBack, pct: None }, Job::HomeScan], ..Default::default() });
    assert_eq!(kinds(&back), vec!["job_convert", "job_scan"]);
    assert!(!back[0].text.contains('%'));
    assert!(check(&Snapshot { jobs: vec![Job::Conversion { step: ConvStep::Check, pct: None }], ..Default::default() })[0].text.contains("checking"));
    assert!(check(&Snapshot { jobs: vec![Job::HomeScan], ..Default::default() })[0].action.is_none());
}
