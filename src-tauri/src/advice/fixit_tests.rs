use super::*;
use crate::advice::{BootFact, Gathered, HistoryFact, LogFact, PressureFact, StartLineFact};
use crate::report::scrub::ScrubCtx;
use std::path::Path;

const NOW: i64 = 1_800_000_000;
const DAY: i64 = 86_400;

fn full() -> Gathered {
    use crate::games::summary::{HotFact, Hotter, SlowFact, Slower};
    Gathered {
        drives: Some(vec![crate::sample::disks::Drive { mount: "/".into(), device: "d".into(), fs: "ext4".into(), total_bytes: 1000, used_bytes: 920, avail_bytes: 80, model: None, temp_c: None, disk: None, disks: vec![] }]),
        cleanable: Some(7_000_000_000),
        log: Some(LogFact { repeated: Some(("example-source".into(), 120)), failed: vec!["example-sync.service".into()] }),
        boot: Some(BootFact { measured_ms: 45_000, slowest: Some(("example-unit".into(), 9_000)) }),
        failed_owner: Some(vec!["example-sync.service".into()]),
        history: Some(HistoryFact { cpu_level: Some(80.0), cpu_hours: 3.0, cpu_last_s: Some(NOW - 600), covers_days: 6.0, cpu_typical: Some(80.0), cpu_baseline: Some(60.0), ..Default::default() }),
        pressure: Some(PressureFact { days: 4, top: vec!["example-browser".into()] }),
        updates: Some(crate::updates::UpdateFact { count: 5, community: 0, waiting_since: Some(NOW - 20 * DAY), last_update_s: Some(NOW - 30 * DAY), command: "sudo pacman -Syu".into() }),
        game_hot: Some(HotFact { key: "steam:7".into(), name: "Example Racer".into(), hotter: Hotter { part: "graphics card", recent: 78.0, usual: 69.0, earlier: 8 }, others: 0 }),
        game_slow: Some(SlowFact { key: "steam:7".into(), name: "Example Racer".into(), slower: Slower { last: 50.0, usual: 70.0, previous: 5, below_pct: 28.6 } }),
        battery: Some(vec![crate::batterylog::Evening { key: "hidpp_battery_0".into(), label: "Example Mouse".into(), level: 28, t_low_s: NOW + 3600, per_day: 31.0, cycle_s: NOW - DAY }]),
        start_line: Some(StartLineFact { line: Some("hl.exec_cmd(\"~/bin/example --hidden\")".into()), includes_unread: false }),
        crashes: Some(vec![("example-app".into(), "SIGSEGV".into()); 3]),
        fans: Some(crate::advice::fanwatch::FanFact { stopped: vec![crate::advice::fanwatch::StoppedFan { id: "board/fan3".into(), label: "Fan 3".into(), part: "the processor".into(), temp_c: 45.0, named: false, very_hot: false, at_top: false, long_rest: false, again: ("the processor", 92.0), hot: false, always: true, last_day: None }], loud: vec![] }),
        ..Default::default()
    }
}

fn strip(g: &mut Gathered, need: &str) {
    match need {
        "drives" => g.drives = None,
        "log" => g.log = None,
        "boot" => g.boot = None,
        "failed_owner" => g.failed_owner = None,
        "history" => g.history = None,
        "pressure" => g.pressure = None,
        "updates" => g.updates = None,
        "game_hot" => g.game_hot = None,
        "game_slow" => g.game_slow = None,
        "battery" => g.battery = None,
        "start_line" => g.start_line = None,
        "crashes" => g.crashes = None,
        "fans" => g.fans = None,
        other => panic!("a fact this test cannot remove: {other}"),
    }
}

const WANTED: [&str; 14] = ["service_failed", "log_errors", "crash_loop", "drive_full", "slow_start", "updates_waiting", "hot_hour", "temp_trend", "memory_pressure", "game_hotter", "game_slower", "battery_evening", "start_line", "fan_stopped"];

#[test]
fn every_situation_in_the_brief_has_an_entry_and_every_entry_is_a_real_card_kind() {
    for k in WANTED {
        assert!(CATALOGUE.iter().any(|e| e.kind == k), "no entry for {k}");
    }
    assert_eq!(CATALOGUE.len(), WANTED.len());
    for e in CATALOGUE {
        assert!(crate::advice::hide::known(e.kind), "{} is not a card kind", e.kind);
        assert!(!e.needs.is_empty(), "{} names no fact", e.kind);
    }
    let mut kinds: Vec<_> = CATALOGUE.iter().map(|e| e.kind).collect();
    kinds.sort();
    kinds.dedup();
    assert_eq!(kinds.len(), CATALOGUE.len(), "one entry per kind");
}

#[test]
fn each_entry_builds_from_its_facts_and_from_nothing_else() {
    let g = full();
    let f = g.facts();
    for e in CATALOGUE {
        let guide = guide_for(e.kind, &f, NOW).unwrap_or_else(|| panic!("{} did not build from the full facts", e.kind));
        assert_eq!(guide.kind, e.kind);
        assert!(!guide.facts.is_empty() && guide.facts.iter().all(|x| x.len() > 10), "{}: facts are the card's own words", e.kind);
        assert!(!guide.steps.is_empty() && !guide.explanation.is_empty(), "{}", e.kind);
        assert!(guide_for(e.kind, &Gathered::default().facts(), NOW).is_none(), "{} built from nothing", e.kind);
    }
    assert!(guide_for("cleanable", &f, NOW).is_none(), "a kind with no entry");
    assert!(guide_for("nonsense", &f, NOW).is_none());
}

#[test]
fn an_entry_is_not_offered_when_any_one_fact_it_needs_is_missing() {
    for e in CATALOGUE {
        for need in e.needs {
            let mut g = full();
            strip(&mut g, need);
            assert!(guide_for(e.kind, &g.facts(), NOW).is_none(), "{} still built without {need}", e.kind);
        }
    }
}

#[test]
fn the_facts_are_the_cards_own_figures_not_filler() {
    let g = full();
    let f = g.facts();
    let text = |k: &str| guide_for(k, &f, NOW).unwrap().facts.join(" ");
    assert!(text("service_failed").contains("example-sync.service"));
    assert!(text("crash_loop").contains("example-app has crashed 3 times"));
    assert!(text("drive_full").contains("92% full"));
    assert!(text("slow_start").contains("45 seconds") && text("slow_start").contains("example-unit"));
    assert!(text("updates_waiting").contains("5 updates"));
    assert!(text("game_slower").contains("50 frames per second") && text("game_slower").contains("usual 70"));
    assert!(text("battery_evening").contains("Example Mouse") && text("battery_evening").contains("28%"));
    assert!(text("memory_pressure").contains("4 of the last 7 days") && text("memory_pressure").contains("example-browser"));
}

#[test]
fn a_service_guide_names_the_unit_in_its_commands_and_offers_the_existing_switch() {
    let g = full();
    let guide = guide_for("service_failed", &g.facts(), NOW).unwrap();
    let cmds: Vec<&str> = guide.steps.iter().filter_map(|s| if let Step::CopyCommand { text, .. } = s { Some(text.as_str()) } else { None }).collect();
    assert_eq!(cmds, ["systemctl --user status example-sync.service", "journalctl --user -u example-sync.service -n 50 --no-pager"]);
    assert!(guide.steps.contains(&Step::DoAction { action: Action::SwitchServiceOff { unit: "example-sync.service".into() }, label: "Switch it off for the next login (you see a preview first)".into() }));
    let v = guide.view();
    let sw = v.steps.iter().find(|s| s.kind == "do_action").unwrap();
    assert_eq!((sw.action, sw.unit.as_deref()), (Some("switch_service_off"), Some("example-sync.service")));
}

#[test]
fn a_word_that_is_not_a_plain_unit_or_program_name_never_reaches_a_command() {
    for bad in ["x; rm -rf ~.service", "-a.service", "a b.service", "a$(id).service", "a`id`.service", "a\nb.service", "a|b.service", "noending", ".hidden.service", "a'b.service", ""] {
        assert!(!valid_unit(bad), "{bad:?}");
        let mut g = full();
        g.failed_owner = Some(vec![bad.to_string()]);
        assert!(guide_for("service_failed", &g.facts(), NOW).is_none(), "{bad:?} made a guide");
    }
    for bad in ["a b", "-x", "a;b", "a/b", "$(id)", "a\"b", "", ".x"] {
        assert!(!valid_word(bad), "{bad:?}");
    }
    let mut g = full();
    g.crashes = Some(vec![("bad name; ls".into(), "SIGSEGV".into()); 3]);
    assert!(guide_for("crash_loop", &g.facts(), NOW).is_none());
    assert!(valid_unit("example-sync@3.service") && valid_unit("a.timer") && valid_word("hl2_linux") && valid_word("c++filt"));
}

#[test]
fn every_step_is_a_known_page_a_fixed_kind_of_command_or_an_existing_action() {
    let route = include_str!("../../../renderer/js/lib/route.js");
    for p in Page::ALL {
        assert!(route.contains(&format!("'{}'", p.id())), "the window has no page {}", p.id());
    }
    let allowed = ["systemctl ", "journalctl ", "coredumpctl ", "systemd-analyze ", "free ", "sudo pacman -Syu", "paru"];
    let g = full();
    let f = g.facts();
    for e in CATALOGUE {
        for s in &guide_for(e.kind, &f, NOW).unwrap().steps {
            if let Step::CopyCommand { text, .. } = s {
                if e.kind == "start_line" {
                    continue; // a line for the owner's own config, not a command
                }
                assert!(allowed.iter().any(|a| text.starts_with(a)), "{}: {text}", e.kind);
                assert!(!text.contains([';', '|', '&', '$', '`', '>', '<', '\n', '\\']), "{}: {text}", e.kind);
            }
        }
    }
    // nothing here can run or elevate anything
    let src = include_str!("fixit.rs");
    let code = src.split("#[cfg(test)]").next().unwrap();
    for banned in ["pkexec", "Runner", "Command::new", "std::process", "spawn"] {
        assert!(!code.lines().filter(|l| !l.trim_start().starts_with("//")).any(|l| l.contains(banned)), "the catalogue must not use {banned}");
    }
}

#[test]
fn the_update_step_copies_the_same_command_the_card_shows() {
    let mut g = full();
    let cmd = |g: &Gathered| guide_for("updates_waiting", &g.facts(), NOW).unwrap().steps.iter().find_map(|s| if let Step::CopyCommand { text, .. } = s { Some(text.clone()) } else { None }).unwrap();
    assert_eq!(cmd(&g), crate::updates::COMMAND_REPO);
    g.updates.as_mut().unwrap().command = "paru && flatpak update".into();
    assert_eq!(cmd(&g), "paru && flatpak update");
    // not waiting long enough: the card is silent, so the guide is too
    g.updates.as_mut().unwrap().waiting_since = Some(NOW - DAY);
    g.updates.as_mut().unwrap().last_update_s = Some(NOW - DAY);
    assert!(guide_for("updates_waiting", &g.facts(), NOW).is_none());
}

#[test]
fn the_card_says_a_guide_exists_only_when_one_does() {
    let g = full();
    let cards = crate::advice::cards(&g.facts(), &crate::advice::hide::Hidden::default(), NOW);
    let by = |k: &str| cards.iter().find(|c| c.kind == k).unwrap_or_else(|| panic!("no {k} card"));
    assert!(by("service_failed").help && by("drive_full").help && by("game_slower").help);
    assert!(!by("cleanable").help, "no entry for it");
    let none = crate::advice::cards(&Gathered::default().facts(), &crate::advice::hide::Hidden::default(), NOW);
    assert!(none.iter().all(|c| !c.help));
}

// ---- Explain this ----

fn ctx() -> ScrubCtx {
    ScrubCtx::new(Path::new("/home/jdoe"), &["jdoe"], &["Starlight.local", "pc"])
}

fn line(source: &str, message: &str) -> LogLine {
    LogLine { time: "21:04:55".into(), source: source.into(), message: message.into() }
}

fn hostile_guide() -> Guide {
    Guide { kind: "service_failed", title: "A service failed".into(), explanation: "It stopped.".into(), facts: vec!["jdoe's service example@jdoe.service failed in /home/jdoe/Documents/secret plans/x.log on Starlight.local at 192.168.1.5".into()], steps: vec![] }
}

#[test]
fn the_copied_text_has_the_problem_the_facts_and_log_lines_and_nothing_private() {
    let lines = [
        line("example-app", "Dec 10 21:04:55 pc example[4242]: jdoe opened /home/jdoe/Pictures/holiday/a b.png (uid=1000)"),
        line("example-app", "Dec 10 21:04:56 Starlight.local systemd[1]: user@1000.service: Failed at /run/user/1000/bus, mac aa:bb:cc:dd:ee:ff"),
        line("example-app", "dev-disk-by\\x2duuid-0a1b2c3d\\x2d4e5f\\x2d6a7b\\x2d8c9d\\x2d0e1f2a3b4c5d.device timed out; /dev/disk/by-uuid/0a1b2c3d-4e5f-6a7b-8c9d-0e1f2a3b4c5d"),
        line("example-app", "-- Boot 0123456789abcdef0123456789abcdef --"),
    ];
    let t = explain_text(&hostile_guide(), &lines, &ctx(), Some("Example Linux"));
    assert!(t.starts_with("Problem: A service failed"), "{t}");
    for private in ["jdoe", "Starlight", "192.168", "secret plans", "holiday", "4242", "uid=1000", "user@1000", "run/user/1000", "aa:bb", "0a1b2c3d", "0123456789abcdef", "21:04:55 pc "] {
        assert!(!t.contains(private), "{private} left in {t}");
    }
    assert!(t.contains("example@") && t.contains("failed") && t.contains("Relevant log lines:"), "{t}");
    assert!(t.contains("this-pc") && t.contains("~/"), "{t}");
}

#[test]
fn the_text_is_cut_to_the_bound_after_scrubbing_and_still_ends_with_the_question() {
    let many: Vec<LogLine> = (0..400).map(|i| line("example", &format!("line number {i} of a long, repeated error from /home/jdoe/x"))).collect();
    let t = explain_text(&hostile_guide(), &many, &ctx(), Some("Example Linux"));
    assert!(t.len() <= EXPLAIN_MAX, "{} bytes", t.len());
    assert!(t.contains("left out to keep this short") && t.contains("Could you tell me"), "{t}");
    // an enormous fact is cut too, on a character boundary
    let mut g = hostile_guide();
    g.facts = vec!["é".repeat(6000)];
    let t = explain_text(&g, &[], &ctx(), None);
    assert!(t.len() <= EXPLAIN_MAX && t.ends_with("(cut off)"), "{}", t.len());
    // control characters in a log line are dropped
    let t = explain_text(&hostile_guide(), &[line("example", "bad\u{7}\u{1b}[31m line")], &ctx(), None);
    assert!(!t.contains('\u{7}') && !t.contains('\u{1b}'));
}

#[test]
fn the_log_lines_asked_for_are_the_ones_the_logs_page_reads_for_that_card() {
    let g = full();
    let f = g.facts();
    assert_eq!(log_query("service_failed", &f), Some(Some("example-sync".to_string())));
    assert_eq!(log_query("log_errors", &f), Some(Some("example-source".to_string())));
    assert_eq!(log_query("crash_loop", &f), Some(Some("systemd-coredump".to_string())));
    assert_eq!(log_query("drive_full", &f), None);
    assert_eq!(log_query("service_failed", &Gathered::default().facts()), None);
}

#[test]
fn a_name_that_would_be_split_by_the_line_cut_is_removed_before_the_cut_not_left_in_part() {
    // the user name starts just before character 300 of the message
    let c = ScrubCtx::new(Path::new("/home/jdoe"), &["Johannes-Albrecht-Example"], &[]);
    let filler = "x".repeat(285);
    let t = explain_text(&hostile_guide(), &[line("app", &format!("{filler} Johannes-Albrecht-Example tail"))], &c, None);
    assert!(!t.contains("Johannes") && !t.contains("Albrecht"), "{t}");
    // and a line that is longer than the cut is cut, after the scrub
    let t = explain_text(&hostile_guide(), &[line("app", &"word ".repeat(200))], &c, None);
    let kept = t.lines().find(|l| l.contains("word word")).unwrap();
    assert!(kept.chars().count() <= LINE_CHARS + 1, "{}", kept.chars().count());
}

#[test]
fn what_the_text_says_it_removed_is_what_the_scrubber_does_and_the_distribution_comes_from_the_system() {
    let t = explain_text(&hostile_guide(), &[], &ctx(), Some("Example Linux"));
    assert!(t.contains("Lunaris removed what it recognises (your user name, home folder, computer name, network addresses, serial numbers). Read it before you paste it anywhere."), "{t}");
    assert!(!t.contains("Names, addresses and serial numbers were removed") && !t.contains("Arch"), "{t}");
    assert!(t.contains("This is a Example Linux desktop."), "{t}");
    let none = explain_text(&hostile_guide(), &[], &ctx(), None);
    assert!(!none.contains("This is a") && none.contains("Could you tell me what is likely to cause this"), "{none}");
    // the name is read from /etc/os-release: PRETTY_NAME, else NAME, never anything odd
    assert_eq!(distro_name("NAME=\"Example\"\nPRETTY_NAME=\"Example Linux 3\"\nID=example\n").as_deref(), Some("Example Linux 3"));
    assert_eq!(distro_name("NAME=Example\nID=x\n").as_deref(), Some("Example"));
    assert_eq!(distro_name("ID=example\n"), None);
    assert_eq!(distro_name("PRETTY_NAME=\"bad\u{7}name\"\n"), None);
    assert_eq!(distro_name(&format!("PRETTY_NAME=\"{}\"\n", "x".repeat(200))), None);
}

#[test]
fn every_line_of_the_copied_text_is_scrubbed_including_e_mail_ssid_and_disk_ids() {
    let lines = [
        line("example-app", "Dec 10 21:04:55 pc smartd[1]: Device: /dev/sda, Samsung SSD 850 EVO, S/N:S3Z9NB0K123456X, WWN:5-002538-e40a1b2c3"),
        line("example-app", "Dec 10 21:04:56 pc NetworkManager[2]: <info> starting connection 'Smith Family' for anna.example@mail.test"),
    ];
    let t = explain_text(&hostile_guide(), &lines, &ctx(), None);
    for private in ["S3Z9NB0K", "002538", "Smith", "anna.example@mail.test"] {
        assert!(!t.contains(private), "{private} left in {t}");
    }
}

#[test]
fn a_log_line_in_the_copied_text_is_what_a_question_would_show() {
    // The name of the network is only known as one because of the program that wrote the line; the owner's real name
    // and the deeper folders go as in a question.
    let c = ctx().with_names(&["Jane Doe"]);
    let lines = [
        line("NetworkManager", "device (wlan0): no secrets for 'Smith Family'"),
        line("example-app", "Jane Doe cannot read /opt/example/acme-corp/offer.odt"),
        line("jdoe-sync", "stopped"),
        line("example-app", "password:\nhunter2"),
    ];
    let t = explain_text(&hostile_guide(), &lines, &c, None);
    for l in &lines {
        let want = format!("\n21:04:55 {}: {}\n", crate::report::scrub::scrub_for_claude(&l.source, &c), crate::report::scrub::message_for_claude(&l.source, &l.message, &c).after);
        assert!(t.contains(&want), "{want} not in {t}");
    }
    for private in ["Smith", "Jane", "acme", "jdoe", "hunter2"] {
        assert!(!t.contains(private), "{private} left in {t}");
    }
    let mut g = hostile_guide();
    g.facts = vec!["Jane Doe's /opt/example/acme-corp/run stopped".into()];
    let t = explain_text(&g, &[], &c, None);
    assert!(!t.contains("Jane") && !t.contains("acme") && t.contains("/opt/example/"), "{t}");
}

#[test]
fn by_hand_steps_have_no_button_data() {
    let v = by_hand("Unplug what is in that socket.").view();
    assert_eq!((v.kind, v.label.as_str()), ("by_hand", "Unplug what is in that socket."));
    assert!(v.page.is_none() && v.arg.is_none() && v.text.is_none() && v.action.is_none() && v.unit.is_none());
}

#[test]
fn service_steps_offer_the_switch_only_for_the_owners_valid_unit() {
    let mine = service_steps("example-sync.service", true);
    assert_eq!(mine.len(), 3);
    assert!(matches!(mine[2], Step::DoAction { action: Action::SwitchServiceOff { .. }, .. }));
    let system = service_steps("example-sync.service", false);
    assert_eq!(system.len(), 2);
    assert!(system.iter().all(|s| matches!(s, Step::CopyCommand { text, .. } if !text.contains("--user"))));
    assert!(service_steps("x; reboot", true).is_empty());
}

#[test]
fn the_service_failed_guide_keeps_its_steps_in_order() {
    let g = full();
    let guide = guide_for("service_failed", &g.facts(), NOW).unwrap();
    let kinds: Vec<&str> = guide.view().steps.iter().map(|s| s.kind).collect();
    assert_eq!(kinds, ["open_page", "copy_command", "copy_command", "do_action", "open_page"]);
}

#[test]
fn the_guide_of_a_fan_speaks_of_the_button_only_when_the_card_has_it() {
    let words = |change: fn(&mut crate::advice::fanwatch::StoppedFan), n: usize| {
        // With `n` above ten: one of the processor's in the heat, beside a cool one.
        let mut g = full();
        let f = g.fans.as_mut().unwrap();
        change(&mut f.stopped[0]);
        f.stopped = vec![f.stopped[0].clone(); n.min(2)];
        if n > 10 {
            (f.stopped[0].hot, f.stopped[0].named) = (true, true);
        }
        guide_for("fan_stopped", &g.facts(), NOW).unwrap().explanation
    };
    assert!(words(|_| (), 1).contains("press \"It may rest\""));
    assert!(words(|_| (), 2).contains("press \"may rest\" for it"));
    assert!(words(|_| (), 11).contains("If you unplugged Fan 3, or it is meant to rest now, press \"may rest\" for it"));
    let hot = words(|f| (f.hot, f.named, f.temp_c) = (true, true, 80.0), 1);
    assert!(!hot.contains("may rest") && hot.contains("worn out"), "{hot}");
}
