use super::*;
use crate::logs::{normalize, normalize_for, LogEntry, Tag};

fn e(t_us: i64, source: &str, msg: &str) -> LogEntry {
    LogEntry { cursor: format!("c{t_us}"), time_us: t_us, priority: 4, source: source.into(), message: msg.into() }
}

/// Tags for `lines` given oldest first (they are handed over newest first, as journalctl -r gives them).
fn tags_of(lines: &[(i64, &str, &str)], ignored: &[String]) -> Vec<Tag> {
    let mut entries: Vec<LogEntry> = lines.iter().map(|(t, s, m)| e(*t, s, m)).collect();
    entries.reverse();
    let norms: Vec<String> = entries.iter().map(|x| normalize_for(&x.source, &x.message)).collect();
    let mut t = tags(&entries, &norms, ignored);
    t.reverse();
    t
}

#[test]
fn a_warning_report_folds_from_cut_here_to_end_trace() {
    let lines = [
        (1_000_000, "kernel", "------------[ cut here ]------------"),
        (1_000_100, "kernel", "WARNING: CPU: 3 PID: 1234 at drivers/gpu/drm/drm_vblank.c:1234 drm_wait_one_vblank+0x1a/0x50"),
        (1_000_200, "kernel", "Modules linked in: example_mod"),
        (1_000_250, "example-app", "an app line in between"),
        (1_000_300, "kernel", "usb 6-4-port2: over-current condition"),
        (1_000_400, "kernel", "something odd the kernel said"),
        (1_000_500, "kernel", "---[ end trace 0000000000000000 ]---"),
        (1_000_600, "kernel", "Call Trace:"),
    ];
    let t = tags_of(&lines, &[]);
    // Only body-shaped lines fold: "something odd" is a message of its own even inside the report.
    assert_eq!(t, vec![Tag::PartOf("kernel_warning"), Tag::Own, Tag::PartOf("kernel_warning"), Tag::Own, Tag::Own, Tag::Own, Tag::PartOf("kernel_warning"), Tag::PartOf(PIECES)]);
}

#[test]
fn an_out_of_memory_report_takes_only_its_own_shapes_and_counts_once() {
    let lines = [
        (5_000_000, "kernel", "example-app invoked oom-killer: gfp_mask=0x140cca(GFP_HIGHUSER_MOVABLE), order=0, oom_score_adj=200"),
        (5_000_100, "kernel", "Mem-Info:"),
        (5_000_200, "kernel", "example_mod: frobnicator 3 lost its way"),
        (5_000_300, "kernel", "[   4242]  1000  4242  2345678  1234567  1234000      567         0 12345678        0           200 example-app"),
        (5_000_400, "kernel", "oom-kill:constraint=CONSTRAINT_NONE,nodemask=(null),task=example-app,pid=4242,uid=1000"),
        (5_000_500, "kernel", "Out of memory: Killed process 4242 (example-app) total-vm:9382712kB"),
        // A second time it ran out of memory, a minute later, without the first line: counted again.
        (65_000_000, "kernel", "oom-kill:constraint=CONSTRAINT_NONE,nodemask=(null),task=example-app,pid=4343,uid=1000"),
        (65_000_100, "kernel", "Out of memory: Killed process 4343 (example-app) total-vm:9382712kB"),
    ];
    let t = tags_of(&lines, &[]);
    let p = Tag::PartOf("oom");
    assert_eq!(t, vec![p, p, Tag::Own, p, Tag::Own, p, Tag::Own, p]);
}

#[test]
fn a_report_ends_with_its_burst_and_has_a_size_bound() {
    // A trace line long after the header is a loose piece, not part of the old report.
    let lines = [(1_000_000, "kernel", "WARNING: CPU: 3 PID: 1 at drivers/example/x.c:1 x_func+0x1/0x2"), (9_000_000, "kernel", "something odd the kernel said"), (9_000_100, "kernel", "Call Trace:")];
    assert_eq!(tags_of(&lines, &[]), vec![Tag::Own, Tag::Own, Tag::PartOf(PIECES)]);
    let mut many: Vec<(i64, &str, &str)> = vec![(0, "kernel", "WARNING: CPU: 3 PID: 1 at drivers/example/x.c:1 x_func+0x1/0x2")];
    for i in 1..=(MAX_REPORT_LINES as i64 + 5) {
        many.push((i, "kernel", " kthread+0xfd/0x130"));
    }
    let t = tags_of(&many, &[]);
    assert_eq!(t.iter().filter(|x| **x == Tag::PartOf("kernel_warning")).count(), MAX_REPORT_LINES);
    assert_eq!(t.iter().filter(|x| **x == Tag::PartOf(PIECES)).count(), 5, "what came after the bound is loose pieces");
}

#[test]
fn an_ignored_header_skips_its_body() {
    let header = "WARNING: CPU: 3 PID: 1 at drivers/example/x.c:1 x_func+0x1/0x2";
    let lines = [(0, "kernel", "------------[ cut here ]------------"), (1, "kernel", "example_mod: the thing it warned about"), (2, "kernel", header), (3, "kernel", "Call Trace:"), (4, "kernel", "unrelated kernel words"), (5, "kernel", "---[ end trace 0000000000000000 ]---")];
    let ignored = vec![format!("kernel\u{1f}{}", normalize_for("kernel", header))];
    // Ignoring the first line never makes a line that is not body-shaped vanish.
    assert_eq!(tags_of(&lines, &ignored), vec![Tag::Skip, Tag::Own, Tag::Own, Tag::Skip, Tag::Own, Tag::Skip]);
}

#[test]
fn a_cut_here_without_a_header_is_a_piece() {
    let lines = [(0, "kernel", "------------[ cut here ]------------"), (1, "kernel", "Call Trace:"), (5_000_000, "kernel", "unrelated kernel words")];
    assert_eq!(tags_of(&lines, &[]), vec![Tag::PartOf(PIECES), Tag::PartOf(PIECES), Tag::Own]);
}

#[test]
fn the_body_shapes_are_recognised_and_ordinary_lines_are_not() {
    for l in [
        "Call Trace:", " <TASK>", " </TASK>", " ? __pfx_kthread+0x10/0x10", " kthread+0xfd/0x130", " ret_from_fork+0x1c3/0x1f0", " i915_gem_do_execbuffer+0x1a/0x50 [i915]", "RSP: 0018:ffffb12340a3fd20 EFLAGS: 00010246",
        "RAX: 0000000000000000 RBX: ffff9a1234567800 RCX: 0000000000000000", "R10: 0000000000000000 R11: 0000000000000000 R12: ffff9a1234567800", "Hardware name: ACME Example Board/EX-1, BIOS 0000 01/01/2025", "Tainted: [W]=WARN, [O]=OOT_MODULE",
        "CPU: 3 UID: 0 PID: 1234 Comm: kworker/u64:7 Tainted: G        W  O        6.18.1-example-1 #1", "Modules linked in: nvidia_drm(O) example_mod", "---[ end trace 0000000000000000 ]---",
        "------------[ cut here ]------------", "Workqueue: events_unbound nv_drm_event_work [nvidia_drm]", "RIP: 0010:__nv_drm_handle_flip_event+0x1a2/0x1f0 [nvidia_drm]", "Code: 48 8b 45 00 <0f> 0b eb e2",
        "lowmem_reserve[]: 0 2956 31872 31872 31872", "Node 0 hugepages_total=0 hugepages_free=0 hugepages_surp=0 hugepages_size=2048kB", "Total swap = 0kB", " unevictable:1234 dirty:12 writeback:0",
        " slab_reclaimable:23456 slab_unreclaimable:34567", " sec_pagetables:0 bounce:0", "Node 0 DMA free:13312kB boost:0kB min:64kB", "Mem-Info:", "active_anon:1234567 inactive_anon:23456 isolated_anon:0",
        "8312345 pages RAM", "123456 total pagecache pages", "Tasks state (memory values in pages):", "[  pid  ]   uid  tgid total_vm      rss name",
        "[   1234]     0  1234    12345     2345     1234     1111         0   123456        0          -250 systemd-journal",
        "PKRU: 55555554", "      Not tainted 6.18.1-example-1 #1", "CPU: 0 UID: 0 PID: 1 Comm: swapper/0 Not tainted 6.18.1-example-1 #1", "#PF: supervisor read access in kernel mode", "#PF: error_code(0x0000) - not-present page", "PGD 0 P4D 0", "note: example-app[4242] exited with irqs disabled",
        "FS:  0000000000000000(0000) GS:ffff9a1234567800(0000) knlGS:0000000000000000", "CS:  0010 DS: 0000 ES: 0000 CR0: 0000000080050033", "CR2: 0000000000000008 CR3: 000000012345e000 CR4: 0000000000f50ef0",
        "DR0: 0000000000000000 DR1: 0000000000000000 DR2: 0000000000000000", "DR3: 0000000000000000 DR6: 00000000fffe0ff0 DR7: 0000000000000400", "RBP: ffffb12340a3fd20 R08: 0000000000000000 R09: 0000000000000000",
        "RDX: 0000000000000000 RSI: 0000000000000000 RDI: ffff9a1234567800", "R13: 0000000000000000 R14: 0000000000000000 R15: 0000000000000000", "Kernel Offset: 0x12000000 from 0xffffffff81000000 (relocation range: 0xffffffff80000000-0xffffffffbfffffff)",
        " ? __die+0x23/0x70", " ? asm_exc_page_fault+0x26/0x30", " entry_SYSCALL_64_after_hwframe+0x76/0x7e", "RIP: 0033:0x7f3c5a1b2c3d", "RSP: 002b:00007ffd1234abcd EFLAGS: 00000246 ORIG_RAX: 0000000000000010",
        "task:example-app     state:D stack:0     pid:4242  tgid:4242  ppid:1      flags:0x00004002", "\"echo 0 > /proc/sys/kernel/hung_task_timeout_secs\" disables this message.",
    ] {
        assert!(is_piece(&normalize(l)), "{l:?}");
    }
    for l in ["usb 6-4: new high-speed USB device number 3 using xhci_hcd", "example_mod: frobnicator 3 lost its way", "ucsi_acpi USBC000:00: unknown error 256", "CPU0: Core temperature/speed normal", "Hardware is fine", "Node manager started", "Kernel panic - not syncing: Fatal exception", "BTRFS: Transaction aborted (error -5)", "notebook docked"] {
        assert!(!is_piece(&normalize(l)), "{l:?}");
    }
}

#[test]
fn an_excerpt_is_the_line_cleaned_and_clipped() {
    assert_eq!(excerpt("  disk  said\tno \n twice "), "disk said no twice");
    assert_eq!(excerpt("a\u{202E}b\u{200B}c\u{1b}[31md"), "abc[31md");
    let long = "x".repeat(200);
    let e = excerpt(&long);
    assert_eq!(e.chars().count(), EXCERPT_CHARS + 1);
    assert!(e.ends_with('…'));
    assert_eq!(excerpt(&"y".repeat(EXCERPT_CHARS)), "y".repeat(EXCERPT_CHARS));
    assert_eq!(excerpt(" \u{200B} "), "(an empty message)");
}

#[test]
fn the_report_header_names_the_driver_and_the_function() {
    let o = origin_of("WARNING: nvidia-drm/nvidia-drm-crtc.h:123 at __nv_drm_handle_flip_event+0x1a2/0x1f0 [nvidia_drm], CPU#3: kworker/u64:7/1234").unwrap();
    assert_eq!(o.driver.as_deref(), Some("nvidia-drm"));
    assert_eq!(o.function.as_deref(), Some("__nv_drm_handle_flip_event"));
    assert_eq!(kind_of(o.driver.as_deref()), "the graphics driver");
    let o = origin_of("WARNING: CPU: 3 PID: 1234 at drivers/gpu/drm/amd/amdgpu/amdgpu_dm.c:1234 dm_func+0x1a/0x50").unwrap();
    assert_eq!(o.driver.as_deref(), Some("amdgpu"));
    let o = origin_of("RIP: 0010:cfg80211_roamed+0x2b1/0x2d0 [cfg80211]").unwrap();
    assert_eq!((o.driver.as_deref(), o.function.as_deref()), (Some("cfg80211"), Some("cfg80211_roamed")));
    assert_eq!(kind_of(o.driver.as_deref()), "a network or Bluetooth driver");
    let o = origin_of("kernel BUG at mm/example.c:123!").unwrap();
    assert_eq!(o.driver, None);
    assert!(!o.storage);
    // Storage and file-system code is told apart (a warning there never settles harmless).
    for l in ["WARNING: CPU: 3 PID: 1 at fs/btrfs/transaction.c:2012 btrfs_commit_transaction+0x1a/0x50 [btrfs]", "WARNING: CPU: 3 PID: 1 at block/blk-core.c:12 submit_bio+0x1/0x2", "WARNING: CPU: 0 PID: 1 at drivers/nvme/host/core.c:12 nvme_x+0x1/0x2 [nvme_core]",
        "WARNING: CPU: 0 PID: 1 at drivers/usb/storage/usb.c:12 usb_stor_x+0x1/0x2", "WARNING: CPU: 0 PID: 1 at mm/page-writeback.c:12 wb_x+0x1/0x2", "RIP: 0010:dm_bufio_x+0x1/0x2 [dm_bufio]", "WARNING: CPU: 0 PID: 1 at example/zfs/x.c:1 zfs_x+0x1/0x2 [zfs]"] {
        assert!(origin_of(l).unwrap().storage, "{l}");
    }
    for l in ["WARNING: CPU: 0 PID: 1 at drivers/mmc/core/core.c:1 mmc_x+0x1/0x2", "WARNING: CPU: 0 PID: 1 at drivers/block/loop.c:1 loop_x+0x1/0x2", "WARNING: CPU: 0 PID: 1 at drivers/nvdimm/bus.c:1 x_y+0x1/0x2",
        "WARNING: CPU: 0 PID: 1 at mm/vmscan.c:1 shrink_x+0x1/0x2", "WARNING: CPU: 0 PID: 1 at mm/shmem.c:1 shmem_x+0x1/0x2"] {
        assert!(origin_of(l).unwrap().storage, "{l}");
    }
    // Path components, not prefixes of other folders.
    for l in ["WARNING: CPU: 0 PID: 1 at drivers/mdio/mdio-bus.c:1 mdiobus_x+0x1/0x2", "WARNING: CPU: 0 PID: 1 at drivers/nvmem/core.c:1 nvmem_x+0x1/0x2"] {
        assert!(!origin_of(l).unwrap().storage, "{l}");
    }
    for l in ["WARNING: nvidia-drm/nvidia-drm-crtc.h:123 at __nv_drm_handle_flip_event+0x1a2/0x1f0 [nvidia_drm]", "WARNING: CPU: 0 PID: 1 at drivers/gpu/drm/display/x.c:1 display_split+0x1/0x2", "WARNING: CPU: 0 PID: 1 at mm/slub.c:1 kmem_x+0x1/0x2"] {
        assert!(!origin_of(l).unwrap().storage, "{l}");
    }
    assert_eq!(kind_of(None), "a part of the kernel itself");
    assert!(origin_of("Call Trace:").is_none());
    // A hostile name is not passed on.
    assert!(origin_of("WARNING: x/y.c:1 at f+0x1/0x2 [rm;-rf]").unwrap().driver.as_deref() != Some("rm;-rf"));
}

#[test]
fn folding_five_thousand_lines_is_cheap() {
    let mut lines: Vec<LogEntry> = Vec::new();
    for i in 0..5000i64 {
        let msg = match i % 5 { 0 => "Call Trace:".to_string(), 1 => format!("WARNING: CPU: 3 PID: {i} at drivers/example/x.c:1 x_func+0x1/0x2"), 2 => format!("example line {i} said something"), 3 => " kthread+0xfd/0x130".to_string(), _ => "Mem-Info:".to_string() };
        lines.push(e(i * 400_000, "kernel", &msg));
    }
    lines.reverse();
    let norms: Vec<String> = lines.iter().map(|x| normalize(&x.message)).collect();
    let start = std::time::Instant::now();
    let t = tags(&lines, &norms, &[]);
    assert_eq!(t.len(), 5000);
    assert!(start.elapsed() < std::time::Duration::from_millis(500), "{:?}", start.elapsed());
}

#[test]
fn a_warn_message_between_cut_here_and_its_first_line_stays_its_own() {
    let lines = [
        (0, "kernel", "------------[ cut here ]------------"),
        (1, "kernel", "BTRFS: Transaction aborted (error -5)"),
        (2, "kernel", "WARNING: CPU: 3 PID: 1234 at fs/btrfs/transaction.c:2012 btrfs_commit_transaction+0x1a/0x50 [btrfs]"),
        (3, "kernel", "Call Trace:"),
        (4, "kernel", "EXT4-fs error (device sda1): ext4_find_entry:1455: inode #2: comm example-app: reading directory lblock 0"),
        (5, "kernel", "I/O error, dev sda, sector 123456 op 0x0:(READ) flags 0x80700 phys_seg 1 prio class 2"),
        (6, "kernel", "---[ end trace 0000000000000000 ]---"),
    ];
    let k = Tag::PartOf("kernel_warning");
    assert_eq!(tags_of(&lines, &[]), vec![k, Tag::Own, Tag::Own, k, Tag::Own, Tag::Own, k]);
}

#[test]
fn oldest_first_input_and_equal_times_give_the_same_tags() {
    let lines = [(7, "kernel", "------------[ cut here ]------------"), (7, "kernel", "WARNING: CPU: 3 PID: 1 at drivers/example/x.c:1 x_func+0x1/0x2"), (7, "kernel", "Call Trace:"), (7, "kernel", "---[ end trace 0000000000000000 ]---")];
    let want = vec![Tag::PartOf("kernel_warning"), Tag::Own, Tag::PartOf("kernel_warning"), Tag::PartOf("kernel_warning")];
    // Newest first, as journalctl -r gives them (equal times keep the journal's order).
    assert_eq!(tags_of(&lines, &[]), want);
    // Oldest first.
    let entries: Vec<LogEntry> = lines.iter().enumerate().map(|(i, (_, s, m))| e(7 + i as i64, s, m)).collect();
    let norms: Vec<String> = entries.iter().map(|x| normalize(&x.message)).collect();
    assert_eq!(tags(&entries, &norms, &[]), want);
}

#[test]
fn two_faults_close_together_count_twice_but_one_fault_once() {
    let one = [(0, "kernel", "BUG: kernel NULL pointer dereference, address: 0000000000000008"), (1, "kernel", "#PF: supervisor read access in kernel mode"), (2, "kernel", "PGD 0 P4D 0"), (3, "kernel", "Oops: 0000 [#1] PREEMPT SMP NOPTI"), (4, "kernel", "note: example-app[4242] exited with irqs disabled")];
    let f = Tag::PartOf("kernel_fault");
    assert_eq!(tags_of(&one, &[]), vec![Tag::Own, f, f, f, f]);
    let two = [(0, "kernel", "BUG: kernel NULL pointer dereference, address: 0000000000000008"), (1, "kernel", "BUG: unable to handle page fault for address: ffffb12340a3fd20")];
    assert_eq!(tags_of(&two, &[]), vec![Tag::Own, Tag::Own]);
    let watchdog = [(0, "kernel", "watchdog: BUG: soft lockup - CPU#3 stuck for 22s! [example-app:4242]"), (1, "kernel", "Call Trace:")];
    assert_eq!(tags_of(&watchdog, &[]), vec![Tag::Own, f]);
}

#[test]
fn a_hung_task_report_folds_into_its_first_line() {
    let lines = [
        (0, "kernel", "INFO: task example-app:4242 blocked for more than 122 seconds."),
        (1, "kernel", "      Not tainted 6.18.1-example-1 #1"),
        (2, "kernel", "\"echo 0 > /proc/sys/kernel/hung_task_timeout_secs\" disables this message."),
        (3, "kernel", "task:example-app     state:D stack:0     pid:4242  tgid:4242  ppid:1      flags:0x00004002"),
        (4, "kernel", "Call Trace:"),
    ];
    let h = Tag::PartOf("hung_task");
    assert_eq!(tags_of(&lines, &[]), vec![Tag::Own, h, h, h, h]);
}

// ---- What a kernel or the service manager writes around a finding ----

/// One second apart at most, so every line is within the same moment.
fn quick<'a>(source: &'a str, lines: &[&'a str]) -> Vec<(i64, &'a str, &'a str)> {
    lines.iter().enumerate().map(|(i, m)| (i as i64 * 1000, source, *m)).collect()
}

#[test]
fn a_trace_through_a_module_with_a_build_id_folds_too() {
    for l in ["_main_loop+0xbd/0x140 [nvidia_modeset 0123456789abcdef0123456789abcdef01234567]", " ? nv_x+0x8b/0x160 [nvidia_drm 0123456789abcdef0123456789abcdef01234567]", "Memory cgroup min protection 0kB -- low protection 0kB", "warn_alloc: 2 callbacks suppressed"] {
        assert!(is_piece(&normalize(l)), "{l:?}");
    }
    assert!(!is_piece(&normalize("_btrfs_printk: 665 callbacks suppressed")), "what a file system left out is not known to be harmless");
}

#[test]
fn the_condition_of_a_warning_belongs_to_it_and_a_message_does_not() {
    let head = "WARNING: nvidia-drm/nvidia-drm-crtc.h:123 at __nv_drm_handle_flip_event+0x1a2/0x1f0 [nvidia_drm], CPU#3: kworker/u64:7/1234";
    let w = Tag::PartOf("kernel_warning");
    for cond in ["nv_flip == NULL", "!list_empty(&dev->list)", "ret < 0 && ret != -EAGAIN", "atomic_read(&x->refs)"] {
        assert_eq!(tags_of(&quick("kernel", &["------------[ cut here ]------------", cond, head, "Call Trace:"]), &[]), vec![w, w, Tag::Own, w], "{cond}");
    }
    // Without "cut here", which is not a warning itself on some kernels.
    assert_eq!(tags_of(&quick("kernel", &["nv_flip == NULL", head, "Call Trace:"]), &[]), vec![w, Tag::Own, w]);
    // Only right before the first line.
    assert_eq!(tags_of(&quick("kernel", &["nv_flip == NULL", "example_mod: frobnicator 3 lost its way", head]), &[]), vec![Tag::Own, Tag::Own, Tag::Own]);
    assert_eq!(tags_of(&[(0, "kernel", "nv_flip == NULL"), (9_000_000, "kernel", head)], &[]), vec![Tag::Own, Tag::Own]);
    // Words are a message, and one that nothing follows is nobody's part.
    for words in ["BTRFS: Transaction aborted (error -5)", "the example drive stopped answering", "timeout"] {
        assert_eq!(tags_of(&quick("kernel", &["------------[ cut here ]------------", words, head]), &[]), vec![w, Tag::Own, Tag::Own], "{words}");
    }
    assert_eq!(tags_of(&quick("kernel", &["------------[ cut here ]------------", "nv_flip == NULL", "Call Trace:"]), &[]), vec![Tag::PartOf(PIECES), Tag::Own, Tag::PartOf(PIECES)]);
}

#[test]
fn a_long_list_of_drivers_goes_on_over_several_lines() {
    let more = "snd_intel_dspcfg libphy rfkill(OE) snd_hwdep snd_pcm mii i2c_smbus gpio_x prom21_x joydev mousedev mac_hid pkcs8_x [last unloaded: example_mod]";
    let w = Tag::PartOf("kernel_warning");
    let head = "WARNING: CPU: 3 PID: 1 at drivers/example/x.c:1 x_func+0x1/0x2";
    assert_eq!(tags_of(&quick("kernel", &[head, "Modules linked in: a b c", more, "Hardware name: ACME Example Board/EX-1, BIOS 0000 01/01/2025"]), &[]), vec![Tag::Own, w, w, w]);
    // The same shape anywhere else is a line of its own.
    assert_eq!(tags_of(&quick("kernel", &[head, "Call Trace:", more]), &[]), vec![Tag::Own, w, Tag::Own]);
    assert_eq!(tags_of(&quick("kernel", &[more]), &[]), vec![Tag::Own]);
}

#[test]
fn a_failed_allocation_and_a_failed_sleep_take_their_tables_along() {
    let a = Tag::PartOf("page_alloc");
    let alloc = ["example-app: page allocation failure: order:5, mode:0x40dc0(GFP_KERNEL|__GFP_COMP|__GFP_ZERO), nodemask=(null),cpuset=/,mems_allowed=0", "CPU: 3 UID: 0 PID: 1234 Comm: example-app Not tainted 6.18.1-example-1 #1", "Call Trace:", " kthread+0xfd/0x130", "Mem-Info:"];
    assert_eq!(tags_of(&quick("kernel", &alloc), &[]), vec![Tag::Own, a, a, a, a]);
    // The kernel writes one line of it before the first line, and one that can come a minute late.
    let around = [(0, "kernel", "warn_alloc: 2 callbacks suppressed"), (10, "kernel", alloc[0]), (20, "kernel", alloc[2]), (75_000_000, "kernel", "Memory cgroup min protection 0kB -- low protection 0kB")];
    assert_eq!(tags_of(&around, &[]), vec![a, Tag::Own, a, a]);
    assert_eq!(tags_of(&quick("kernel", &["Memory cgroup min protection 0kB -- low protection 0kB"]), &[]), vec![Tag::PartOf(PIECES)], "nothing to go with");
    let s = Tag::PartOf("sleep_failed");
    let sleep = ["Freezing user space processes failed after 20.004 seconds (1 tasks refusing to freeze, wq_busy=0):", "task:example-app     state:D stack:0     pid:4242  tgid:4242  ppid:1      flags:0x00004002", "Call Trace:"];
    assert_eq!(tags_of(&quick("kernel", &sleep), &[]), vec![Tag::Own, s, s]);
}

#[test]
fn the_details_after_a_hardware_or_graphics_line_belong_to_it() {
    let (bad, ok) = (Tag::PartOf("hw_error_uncorrected"), Tag::PartOf("hw_error_corrected"));
    let mce = ["mce: [Hardware Error]: CPU 3: Machine Check: 0 Bank 5: bea0000000000108", "mce: [Hardware Error]: TSC 0 ADDR 1ffffc0a3a3b2 MISC d012000100000000", "mce: [Hardware Error]: PROCESSOR 2:870f10 TIME 1796860800 SOCKET 0 APIC 6 microcode 8701021"];
    assert_eq!(tags_of(&quick("kernel", &mce), &[]), vec![Tag::Own, bad, bad]);
    let amd = ["[Hardware Error]: Corrected error, no action required.", "[Hardware Error]: CPU:2 (17:71:0) MC27_STATUS[-|CE|MiscV|-|-|-|SyndV|-|-|-]: 0x982000000002080b", "[Hardware Error]: IPID: 0x0001002e00000500", "[Hardware Error]: Power, Interrupts, etc. Ext. Error Code: 2", "[Hardware Error]: cache level: L3/GEN, tx: GEN, mem-tx: GEN"];
    assert_eq!(tags_of(&quick("kernel", &amd), &[]), vec![Tag::Own, ok, ok, ok, ok]);
    let aer = ["pcieport 0000:00:01.0: PCIe Bus Error: severity=Corrected, type=Physical Layer, (Receiver ID)", "pcieport 0000:00:01.0:   device [1022:1453] error status/mask=00000040/00006000", "pcieport 0000:00:01.0:    [ 6] BadTLP"];
    assert_eq!(tags_of(&quick("kernel", &aer), &[]), vec![Tag::Own, ok, ok]);
    // The firmware's report starts with where it comes from; the line that says how bad it is comes after.
    let ghes = ["{1}[Hardware Error]: Hardware error from APEI Generic Hardware Error Source: 1", "{1}[Hardware Error]: event severity: recoverable", "{1}[Hardware Error]:  Error 0, type: recoverable", "{1}[Hardware Error]:   section_type: memory error"];
    assert_eq!(tags_of(&quick("kernel", &ghes), &[]), vec![bad, Tag::Own, bad, bad]);
    let gpu = ["amdgpu 0000:03:00.0: amdgpu: [gfxhub] page fault (src_id:0 ring:24 vmid:4 pasid:32778)", "amdgpu 0000:03:00.0: amdgpu:  in process example-game pid 4242 thread example-game:cs0 pid 4250", "amdgpu 0000:03:00.0: amdgpu:   in page starting at address 0x0000800100200000 from client 0x1b (UTCL2)", "amdgpu 0000:03:00.0: amdgpu: GCVM_L2_PROTECTION_FAULT_STATUS:0x00401431", "amdgpu 0000:03:00.0: amdgpu: \t Faulty UTCL2 client ID: SQC (data) (0xa)"];
    let g = Tag::PartOf("gpu_reset");
    assert_eq!(tags_of(&quick("kernel", &gpu), &[]), vec![Tag::Own, g, g, g, g]);
    let crash = ["example-app[4242]: segfault at 0 ip 0000564a1b2c3d4e sp 00007ffd1234abcd error 4 in example-app[564a1b2c0000+5000]", "likely on CPU 12 (core 4, socket 0)", "Code: 48 8b 45 00 <0f> 0b eb e2"];
    let c = Tag::PartOf("crash");
    assert_eq!(tags_of(&quick("kernel", &crash), &[]), vec![Tag::Own, c, c]);
}

#[test]
fn a_detail_never_hides_a_worse_line_and_never_stands_for_a_finding() {
    // A word of a worse error after a repaired one stays a row of its own.
    let worse = ["[Hardware Error]: Corrected error, no action required.", "[Hardware Error]: Example fatal condition", "[Hardware Error]: Example uncorrected condition"];
    assert_eq!(tags_of(&quick("kernel", &worse), &[]), vec![Tag::Own, Tag::Own, Tag::Own]);
    // Without the line that says what happened, a detail is not explained.
    let alone = ["[Hardware Error]: IPID: 0x0001002e00000500", "{1}[Hardware Error]:   section_type: memory error", "amdgpu 0000:03:00.0: amdgpu:   in page starting at address 0x0000800100200000 from client 0x1b (UTCL2)"];
    assert_eq!(tags_of(&quick("kernel", &alone), &[]), vec![Tag::Own; 3]);
    assert_eq!(tags_of(&quick("kernel", &["_btrfs_printk: 665 callbacks suppressed"]), &[]), vec![Tag::Own]);
    let left_out = ["_btrfs_printk: 665 callbacks suppressed", "BTRFS warning (device sda2): csum failed root 5 ino 12345 off 0 csum 0x8941f998 expected csum 0x12345678 mirror 1"];
    assert_eq!(tags_of(&quick("kernel", &left_out), &[]), vec![Tag::PartOf("fs_error"), Tag::Own], "more lines like the one that follows");
    // Only a crash writes this line, and the kernel's first line about it is no warning.
    assert_eq!(tags_of(&quick("kernel", &["likely on CPU 12 (core 4, socket 0)"]), &[]), vec![Tag::PartOf("crash")]);
    // Nor is one that comes much later.
    let late = [(0, "kernel", "[Hardware Error]: Corrected error, no action required."), (9_000_000, "kernel", "[Hardware Error]: IPID: 0x0001002e00000500")];
    assert_eq!(tags_of(&late, &[]), vec![Tag::Own, Tag::Own]);
    // A line another family knows keeps it, right after a finding or not.
    let known = ["[Hardware Error]: Corrected error, no action required.", "[Hardware Error]: System Fatal error."];
    assert_eq!(tags_of(&quick("kernel", &known), &[]), vec![Tag::Own, Tag::Own]);
}

#[test]
fn a_program_that_was_forced_to_close_is_not_a_failed_service_as_well() {
    let s = Tag::PartOf("stop_timeout");
    let forced = ["example-sync.service: State 'stop-sigterm' timed out. Killing.", "example-sync.service: Main process exited, code=killed, status=9/KILL", "example-sync.service: Failed with result 'timeout'."];
    assert_eq!(tags_of(&quick("systemd", &forced), &[]), vec![Tag::Own, s, s]);
    let killed = |unit: &str, t: i64| -> Vec<Tag> {
        let last = format!("{unit}: Failed with result 'timeout'.");
        tags_of(&[(0, "systemd", "example-sync.service: State 'stop-sigterm' timed out. Killing."), (t, "systemd", &last)], &[])
    };
    assert_eq!(killed("example-sync.service", 20_000_000), vec![Tag::Own, s]);
    // Another service, or the same one much later, is a failure of its own.
    assert_eq!(killed("example-daemon.service", 1000), vec![Tag::Own, Tag::Own]);
    assert_eq!(killed("example-sync.service", 120_000_000), vec![Tag::Own, Tag::Own]);
    // Any other end is a real failure, forced to close or not.
    let crashed = ["example-sync.service: State 'stop-sigterm' timed out. Killing.", "example-sync.service: Failed with result 'core-dump'.", "example-sync.service: Failed with result 'exit-code'.", "example-sync.service: Main process exited, code=dumped, status=11/SEGV"];
    assert_eq!(tags_of(&quick("systemd", &crashed), &[]), vec![Tag::Own; 4]);
    // It never got going, and did not even stop by itself: the failure is told, not only the forced end.
    let start = ["example-sync.service: start operation timed out. Terminating.", "example-sync.service: State 'stop-sigterm' timed out. Killing.", "example-sync.service: Main process exited, code=killed, status=9/KILL", "example-sync.service: Failed with result 'timeout'."];
    assert_eq!(tags_of(&quick("systemd", &start), &[]), vec![Tag::Own; 4]);
    let watchdog = ["example-sync.service: Watchdog timeout (limit 3min)!", "example-sync.service: State 'stop-watchdog' timed out. Killing.", "example-sync.service: Failed with result 'watchdog'."];
    assert_eq!(tags_of(&quick("systemd", &watchdog), &[]), vec![Tag::Own; 3]);
    // Words like these from another program are nothing of the service manager's.
    assert_eq!(tags_of(&[(0, "systemd", forced[0]), (1, "example-app", forced[2])], &[]), vec![Tag::Own, Tag::Own]);
}
