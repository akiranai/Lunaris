use super::*;
use crate::diagnose::{DriveFacts, UsbPort};
use crate::advice::fixit::{Action, Step};
use crate::logs::normalize;

fn id_of(source: &str, line: &str) -> Option<&'static str> {
    family_of(source, &normalize(line)).map(|f| f.id)
}

fn verdict_of(source: &str, line: &str) -> Option<Verdict> {
    family_of(source, &normalize(line)).map(|f| f.verdict)
}

#[test]
fn the_section_3_lines_land_where_the_spec_says() {
    use Verdict::*;
    assert_eq!(id_of("kernel", "usb 6-4-port2: over-current condition"), Some("usb_overcurrent"));
    assert_eq!(verdict_of("kernel", "usb 7-4-port2: over-current condition"), Some(Look));
    for line in [
        "[UFW BLOCK] IN=eno1 OUT= MAC=01:00:5e:00:00:fb:02:11:22:33:44:55:08:00 SRC=192.168.1.20 DST=224.0.0.251 LEN=72 TOS=0x00 PREC=0x00 TTL=255 ID=0 DF PROTO=UDP SPT=5353 DPT=5353 LEN=52",
        "[UFW BLOCK] IN=eno1 OUT= MAC= SRC=fe80:0000:0000:0000:0211:22ff:fe33:4455 DST=ff02:0000:0000:0000:0000:0000:0000:00fb LEN=110 TC=0 HOPLIMIT=255 FLOWLBL=0 PROTO=UDP SPT=5353 DPT=5353 LEN=70",
        "[UFW BLOCK] IN=eno1 OUT= MAC=01:00:5e:00:00:fb:02:11:22:33:44:66:08:00 SRC=192.168.1.21 DST=224.0.0.251 LEN=72 PROTO=UDP",
    ] {
        assert_eq!(id_of("kernel", line), Some("firewall_block"), "{line}");
        assert_eq!(verdict_of("kernel", line), Some(Harmless));
    }
    for source in ["WebKitWebProcess", "lunaris", "example-app"] {
        let line = "Failed to apply scheduling attributes to thread 4242: Operation not permitted";
        assert_eq!(id_of(source, line), Some("sched_attrs"), "{source}");
        assert_eq!(verdict_of(source, line), Some(Harmless));
    }
    let limit = "Snapshot limit mismatch: 12 Snapper snapshots exceed configured MAX_SNAPSHOT_ENTRIES=8";
    assert_eq!(id_of("limine-snapper-sync", limit), Some("snapshot_notice"));
    assert_eq!(verdict_of("limine-snapper-sync", limit), Some(Look));
    let dep = "DEPRECATED: COMMANDS_BEFORE_SAVE and COMMANDS_AFTER_SAVE are deprecated. Use pre/post hook scripts in /etc/boot/hooks/{pre.d,post.d}/ instead.";
    assert_eq!(id_of("limine-snapper-sync", dep), Some("deprecated_setting"));
    assert_eq!(verdict_of("limine-snapper-sync", dep), Some(Harmless));
    let inhibit = "A backend call failed: Inhibiting other than idle not supported";
    assert_eq!(id_of("/usr/lib/xdg-desktop-portal", inhibit), Some("inhibit_unsupported"));
    assert_eq!(verdict_of("/usr/lib/xdg-desktop-portal", inhibit), Some(Harmless));
    assert_eq!(id_of("python", "file:///home/maren/Documents/example-app/qml/Main.qml:41: TypeError: Cannot read property 'width' of null"), None);
    assert_eq!(id_of("example-tool", "QVariant::load: unknown user type with name effects)."), None);
}

/// (family id, source, line): made-up names throughout.
const REAL: &[(&str, &str, &str)] = &[
    ("fs_error", "kernel", "BTRFS warning (device nvme0n1p2): csum failed root 5 ino 12345 off 0 csum 0x8941f998 expected csum 0x12345678 mirror 1"),
    ("fs_error", "kernel", "BTRFS error (device sda2): parent transid verify failed on 123456789 wanted 100 found 98"),
    ("fs_error", "kernel", "EXT4-fs (sda1): Remounting filesystem read-only"),
    ("fs_error", "kernel", "EXT4-fs error (device sda1): ext4_find_entry:1455: inode #2: comm example-app: reading directory lblock 0"),
    ("fs_error", "kernel", "XFS (sdb1): Metadata corruption detected at xfs_buf_ioend+0x4c/0x1d0, xfs_inode block 0x1234 xfs_inode_buf_verify"),
    ("disk_io", "kernel", "I/O error, dev sda, sector 123456 op 0x0:(READ) flags 0x80700 phys_seg 1 prio class 2"),
    ("disk_io", "kernel", "Buffer I/O error on dev sda1, logical block 1234, async page read"),
    ("disk_io", "kernel", "nvme nvme0: I/O 123 QID 4 timeout, aborting"),
    ("disk_io", "kernel", "ata3.00: failed command: READ FPDMA QUEUED"),
    // Encrypted or combined volumes (device-mapper, software RAID) and virtual drives (review I3).
    ("disk_io", "kernel", "Buffer I/O error on dev dm-0, logical block 1234, async page read"),
    ("disk_io", "kernel", "I/O error, dev dm-2, sector 123456 op 0x1:(WRITE) flags 0x0 phys_seg 1 prio class 2"),
    ("disk_io", "kernel", "Buffer I/O error on dev vda1, logical block 1234, lost async page write"),
    ("disk_io", "kernel", "blk_update_request: I/O error, dev vdb, sector 8 op 0x0:(READ) flags 0x0 phys_seg 1 prio class 0"),
    ("disk_io", "kernel", "Buffer I/O error on dev md0, logical block 1234, async page read"),
    ("disk_io", "kernel", "I/O error, dev md127, sector 8 op 0x0:(READ) flags 0x0 phys_seg 1 prio class 2"),
    ("disk_io", "smartd", "Device: /dev/sda [SAT], Failed SMART usage Attribute: 5 Reallocated_Sector_Ct."),
    ("disk_io", "smartd", "Device: /dev/sda [SAT], 1 Currently unreadable (pending) sectors"),
    ("disk_io", "smartd", "Device: /dev/sda [SAT], 1 Offline uncorrectable sectors"),
    ("hw_error_uncorrected", "kernel", "pcieport 0000:00:01.0: AER: Multiple Uncorrected (Fatal) error message received from 0000:01:00.0"),
    ("hw_error_uncorrected", "kernel", "pcieport 0000:00:01.0: AER: Uncorrectable (Non-Fatal) error message received from 0000:01:00.0"),
    ("hw_error_uncorrected", "kernel", "pcieport 0000:00:01.0: PCIe Bus Error: severity=Uncorrectable (Non-Fatal), type=Transaction Layer"),
    ("hw_error_corrected", "kernel", "pcieport 0000:00:01.0: AER: Correctable error message received from 0000:01:00.0"),
    ("hw_error_corrected", "kernel", "pcieport 0000:00:01.0: PCIe Bus Error: severity=Correctable, type=Physical Layer"),
    ("net_firmware", "kernel", "Bluetooth: hci0: Failed to load firmware file example.bseq (-2)"),
    ("net_firmware", "kernel", "iwlwifi 0000:02:00.0: Failed to load firmware chunk"),
    ("service_failed", "systemd", "example-sync.service: Main process exited, code=exited, status=203/EXEC"),
    ("disk_io", "smartd", "Device: /dev/sda [SAT], FAILED SMART self-check. BACK UP DATA NOW!"),
    ("disk_full", "example-app", "write failed: No space left on device"),
    ("disk_full", "kernel", "cp: error writing 'example.bin': No space left on device"),
    ("hw_error_uncorrected", "kernel", "pcieport 0000:00:01.0: AER: Uncorrected (Non-Fatal) error message received from 0000:01:00.0"),
    ("hw_error_uncorrected", "kernel", "pcieport 0000:00:01.0: PCIe Bus Error: severity=Uncorrected (Fatal), type=Transaction Layer, (Receiver ID)"),
    ("hw_error_uncorrected", "kernel", "EDAC MC0: 1 UE memory read error on CPU_SrcID#0_Ha#0_Chan#1_DIMM#0 (channel:1 slot:0 page:0x1234 offset:0x0)"),
    ("thermal_critical", "kernel", "thermal thermal_zone0: critical temperature reached (105 C), shutting down"),
    ("thermal_critical", "kernel", "acpi LNXTHERM:00: critical temperature reached"),
    ("gpu_reset", "kernel", "amdgpu 0000:03:00.0: amdgpu: ring gfx_0.0.0 timeout, signaled seq=1 emitted seq=2"),
    ("gpu_reset", "kernel", "amdgpu 0000:03:00.0: amdgpu: GPU reset begin!"),
    ("gpu_reset", "kernel", "NVRM: Xid (PCI:0000:01:00): 79, pid=1234, name=example-app, GPU has fallen off the bus."),
    ("gpu_reset", "kernel", "i915 0000:00:02.0: [drm] GPU HANG: ecode 9:1:85dffffb, in example-app [4242]"),
    ("gpu_reset", "kernel", "nouveau 0000:01:00.0: fifo: fault 00 [READ] at 0000000000001000 engine 00 [GR] client 05"),
    ("oom", "kernel", "Out of memory: Killed process 4242 (example-app) total-vm:8123456kB, anon-rss:4123456kB, file-rss:0kB"),
    ("oom", "kernel", "oom-kill:constraint=CONSTRAINT_NONE,nodemask=(null),cpuset=/,mems_allowed=0,global_oom,task_memcg=/user.slice,task=example-app,pid=4242,uid=1000"),
    ("oom", "kernel", "oom_reaper: reaped process 4242 (example-app), now anon-rss:0kB, file-rss:0kB, shmem-rss:0kB"),
    ("oom", "systemd-oomd", "Killed /user.slice/user-1000.slice/app.slice/example-app.service due to memory pressure for /user.slice/user-1000.slice being 70.12% > 50.00% for > 20s"),
    ("hw_error_corrected", "kernel", "pcieport 0000:00:01.0: AER: Corrected error message received from 0000:01:00.0"),
    ("hw_error_corrected", "kernel", "pcieport 0000:00:01.0: PCIe Bus Error: severity=Corrected, type=Physical Layer, (Receiver ID)"),
    ("hw_error_corrected", "kernel", "EDAC MC0: 1 CE memory read error on CPU_SrcID#0_Ha#0_Chan#1_DIMM#0 (channel:1 slot:0 page:0x1234 offset:0x0)"),
    ("hw_error_corrected", "kernel", "mce: [Hardware Error]: Machine check events logged"),
    ("thermal_throttle", "kernel", "CPU0: Core temperature above threshold, cpu clock throttled (total events = 12)"),
    ("thermal_throttle", "kernel", "mce: CPU3: Package temperature above threshold, cpu clock throttled (total events = 5)"),
    ("usb_overcurrent", "kernel", "usb 6-4-port2: over-current condition"),
    ("usb_overcurrent", "kernel", "usb 7-4-port2: over-current change #1"),
    ("usb_overcurrent", "kernel", "usb 3-1.2-port1: over-current condition"),
    // The kernel's root-hub form.
    ("usb_overcurrent", "kernel", "usb usb6-port3: over-current condition"),
    ("usb_unstable", "kernel", "usb 6-4: device descriptor read/64, error -71"),
    ("usb_unstable", "kernel", "usb 6-4: device not accepting address 5, error -71"),
    ("usb_unstable", "kernel", "usb 6-4: unable to enumerate USB device"),
    ("usb_unstable", "kernel", "usb 6-4: reset full-speed USB device number 3 using xhci_hcd"),
    ("usb_unstable", "kernel", "usb 3-2: reset SuperSpeed USB device number 4 using xhci_hcd"),
    ("crash", "systemd-coredump", "Process 4242 (example-app) of user 1000 dumped core."),
    ("crash", "kernel", "example-app[4242]: segfault at 0 ip 00007f3c5a1b2c3d sp 00007ffd1234abcd error 4 in libc.so.6[7f3c5a000000+1b000] likely on CPU 3 (core 1, socket 0)"),
    ("crash", "kernel", "traps: example-app[4242] general protection fault ip:7f3c5a1b2c3d sp:7ffd1234abcd error:0 in libexample.so[7f3c5a000000+1b000]"),
    ("service_failed", "systemd", "example-sync.service: Failed with result 'exit-code'."),
    ("service_failed", "systemd", "Failed to start example-sync.service - Example sync job."),
    ("service_failed", "systemd", "example-sync.service: Main process exited, code=exited, status=1/FAILURE"),
    ("service_failed", "systemd", "example-sync.service: Start request repeated too quickly."),
    ("service_failed", "systemd", "example-sync.service: Scheduled restart job, restart counter is at 5."),
    ("snapshot_notice", "limine-snapper-sync", "Snapshot limit mismatch: 12 Snapper snapshots exceed configured MAX_SNAPSHOT_ENTRIES=8"),
    ("snapshot_notice", "snap-pac", "Error: could not create the pre snapshot"),
    ("snapshot_notice", "snapperd", "creating snapshot failed"),
    ("net_flap", "kernel", "e1000e 0000:00:1f.6 eno1: NIC Link is Down"),
    ("net_flap", "kernel", "r8169 0000:03:00.0 enp3s0: Link is Up - 1Gbps/Full - flow control rx/tx"),
    ("net_flap", "kernel", "iwlwifi 0000:02:00.0: Microcode SW error detected. Restarting 0x0."),
    ("net_flap", "kernel", "iwlwifi 0000:02:00.0: Start IWL Error Log Dump:"),
    ("net_flap", "kernel", "Bluetooth: hci0: command 0x0c03 tx timeout"),
    ("net_flap", "kernel", "Bluetooth: hci0: Opcode 0x0c03 failed: -110"),
    ("boot_firmware", "kernel", "ACPI Error: AE_NOT_FOUND, While resolving a named reference package element - _SB.PCI0.LPCB.EC0 (20240322/dspkginit-438)"),
    ("boot_firmware", "kernel", "ACPI BIOS Error (bug): Could not resolve symbol [_SB.PCI0], AE_NOT_FOUND (20240322/psargs-330)"),
    ("boot_firmware", "kernel", "ACPI Warning: SystemIO range 0x0000000000000b00-0x0000000000000b07 conflicts with OpRegion"),
    ("boot_firmware", "kernel", "[Firmware Bug]: TSC ADJUST: CPU0: -1234 force to 0"),
    ("boot_firmware", "kernel", "pci 0000:00:00.2: [Firmware Warn]: example window conflict"),
    ("firewall_block", "kernel", "[UFW BLOCK] IN=eno1 OUT= MAC= SRC=192.168.1.20 DST=224.0.0.251 LEN=72 PROTO=UDP"),
    ("firewall_block", "kernel", "[UFW AUDIT] IN=eno1 OUT= MAC= SRC=192.168.1.20 DST=224.0.0.251 LEN=72 PROTO=UDP"),
    ("firewall_block", "kernel", "[UFW LIMIT BLOCK] IN=eno1 OUT= MAC= SRC=192.168.1.20 DST=192.168.1.5 LEN=60 PROTO=TCP"),
    ("firewall_block", "kernel", "filter_IN_public_REJECT: IN=eno1 OUT= MAC= SRC=192.168.1.20 DST=192.168.1.5 PROTO=TCP"),
    ("firewall_block", "kernel", "FINAL_REJECT: IN=eno1 OUT= MAC= SRC=192.168.1.20 DST=192.168.1.5 PROTO=TCP"),
    ("sched_attrs", "example-app", "Failed to apply scheduling attributes to thread 4242: Operation not permitted"),
    ("sched_attrs", "lunaris", "Failed to apply scheduling attributes to thread 17: Operation not permitted"),
    ("inhibit_unsupported", "xdg-desktop-portal", "A backend call failed: Inhibiting other than idle not supported"),
    ("inhibit_unsupported", "/usr/lib/xdg-desktop-portal", "A backend call failed: Inhibiting other than idle not supported"),
    ("deprecated_setting", "example-sync", "DEPRECATED: OLD_NAME is deprecated. Use NEW_NAME instead."),
    ("deprecated_setting", "limine-snapper-sync", "DEPRECATED: A and B are deprecated. Use hooks instead."),
    ("kernel_warning", "kernel", "WARNING: nvidia-drm/nvidia-drm-crtc.h:123 at __nv_drm_handle_flip_event+0x1a2/0x1f0 [nvidia_drm], CPU#3: kworker/u64:7/1234"),
    ("kernel_warning", "kernel", "WARNING: CPU: 3 PID: 1234 at drivers/gpu/drm/drm_vblank.c:1234 drm_wait_one_vblank+0x1a/0x50"),
    ("kernel_warning", "kernel", "WARNING: CPU: 0 PID: 42 at net/wireless/sme.c:1012 cfg80211_roamed+0x2b1/0x2d0 [cfg80211]"),
    ("kernel_fault", "kernel", "BUG: kernel NULL pointer dereference, address: 0000000000000008"),
    ("kernel_fault", "kernel", "BUG: unable to handle page fault for address: ffffb12340a3fd20"),
    ("kernel_fault", "kernel", "BUG: soft lockup - CPU#3 stuck for 22s! [example-app:4242]"),
    ("kernel_fault", "kernel", "kernel BUG at mm/example.c:123!"),
    ("kernel_fault", "kernel", "Oops: 0000 [#1] PREEMPT SMP NOPTI"),
    ("kernel_fault", "kernel", "watchdog: BUG: soft lockup - CPU#3 stuck for 22s! [example-app:4242]"),
    ("kernel_fault", "kernel", "Oops: invalid opcode: 0000 [#1] PREEMPT SMP NOPTI"),
    ("kernel_fault", "kernel", "invalid opcode: 0000 [#1] PREEMPT SMP NOPTI"),
    ("hung_task", "kernel", "INFO: task example-app:4242 blocked for more than 122 seconds."),
    ("hung_task", "kernel", "INFO: task kworker/u64:7:1234 blocked for more than 245 seconds."),
    ("kernel_fault", "kernel", "Oops: general protection fault, probably for non-canonical address 0xdead000000000100: 0000 [#1] PREEMPT SMP NOPTI"),
    ("kernel_fault", "kernel", "general protection fault, probably for non-canonical address 0xdead000000000100: 0000 [#1] PREEMPT SMP NOPTI"),
];

#[test]
fn every_family_matches_its_real_shaped_lines() {
    for (want, source, line) in REAL {
        assert_eq!(id_of(source, line), Some(*want), "{source}: {line}");
    }
    for f in FAMILIES {
        assert!(REAL.iter().filter(|(id, _, _)| *id == f.id).count() >= 2, "{} has fewer than two lines", f.id);
    }
    // The uncorrected and corrected forms are told apart.
    assert_eq!(verdict_of("kernel", "pcieport 0000:00:01.0: AER: Uncorrected (Non-Fatal) error message received from 0000:01:00.0"), Some(Verdict::Attention));
    assert_eq!(verdict_of("kernel", "pcieport 0000:00:01.0: AER: Corrected error message received from 0000:01:00.0"), Some(Verdict::Look));
}

#[test]
fn a_firmware_that_never_loaded_starts_at_worth_a_look() {
    assert_eq!(verdict_of("kernel", "Bluetooth: hci0: Failed to load firmware file example.bseq (-2)"), Some(Verdict::Look));
    assert_eq!(verdict_of("kernel", "Bluetooth: hci0: command 0x0c03 tx timeout"), Some(Verdict::Harmless));
}

#[test]
fn review_round_2_lines_keep_their_family_and_verdict() {
    use Verdict::Attention;
    for (source, line, id) in [
        ("kernel", "cp: error writing '/home/maren/watched/file.bin': No space left on device", "disk_full"),
        ("rsync", "rsync: write failed on \"/mnt/backup/watchlist.db\": No space left on device", "disk_full"),
        ("kernel", "nvme nvme0: I/O tag 12 (100c) opcode 0x2 (I/O Cmd) QID 3 timeout, aborting req_op:READ(0) size:4096", "disk_io"),
        ("kernel", "BTRFS error (device sda2): bdev /dev/sda2 errs: wr 0, rd 0, flush 0, corrupt 3, gen 0", "fs_error"),
        ("kernel", "BTRFS error (device sda2): bdev /dev/sda2 errs: wr 1, rd 0, flush 0, corrupt 0, gen 0", "fs_error"),
    ] {
        assert_eq!(id_of(source, line), Some(id), "{line}");
        assert_eq!(verdict_of(source, line), Some(Attention), "{line}");
    }
    assert_eq!(id_of("kernel", "nvme nvme0: Shutdown timeout set to 10 seconds"), None);
}

#[test]
fn near_misses_stay_not_sure() {
    let cases = [
        ("kernel", "usb 6-4: new high-speed USB device number 3 using xhci_hcd"),
        ("kernel", "hub 6-4:1.0: 4 ports detected"),
        ("kernel", "BTRFS info (device nvme0n1p2): using crc32c (crc32c-intel) checksum algorithm"),
        ("kernel", "EXT4-fs (sda1): mounted filesystem with ordered data mode"),
        ("kernel", "ata3: SATA link up 6.0 Gbps (SStatus 133 SControl 300)"),
        ("kernel", "pcieport 0000:00:1c.0: AER: enabled with IRQ 122"),
        ("kernel", "NVRM: loading NVIDIA UNIX x86_64 Kernel Module 570.86.16"),
        ("kernel", "CPU0: Core temperature/speed normal"),
        ("example-app", "example-app: BLOCK size 512 too small"),
        ("kernel", "[UFW ALLOW] IN=eno1 OUT= MAC= SRC=192.168.1.20"),
        ("example-app", "Failed to apply scheduling policy: Permission denied"),
        ("xdg-desktop-portal", "A backend call failed: Could not open document"),
        ("example-app", "example-app[4242]: Segfault handler installed"),
        ("systemd", "Started example-sync.service - Example sync job."),
        ("kernel", "ACPI: button: Power Button [PWRF]"),
        // Review round 1: lines that only look like a family.
        ("example-app", "inotify_add_watch failed: No space left on device"),
        ("systemd", "Failed to add control inotify watch descriptor: No space left on device"),
        ("kernel", "nvme nvme0: Shutdown timeout set to 10 seconds"),
        ("kernel", "nouveau 0000:01:00.0: default colour depth set"),
        ("systemd", "example-sync.service: Main process exited, code=exited, status=0/SUCCESS"),
        ("snapperd", "Cleanup finished with no errors"),
        // Right words, wrong place: the source matters.
        ("example-app", "usb 6-4-port2: over-current condition"),
        ("example-app", "[UFW BLOCK] IN=eno1 OUT= MAC= SRC=192.168.1.20"),
        ("example-app", "Failed to start the example window"),
        ("kernel", "Failed to start example-sync.service - Example sync job."),
        ("example-app", "Snapshot limit mismatch: 12 Snapper snapshots exceed configured MAX_SNAPSHOT_ENTRIES=8"),
        // Kernel reports: only the header line is a family; the body is folded, not judged.
        ("kernel", "Call Trace:"),
        ("kernel", "------------[ cut here ]------------"),
        ("kernel", "Hardware name: ACME Example Board/EX-1, BIOS 0000 01/01/2025"),
        ("kernel", "RIP: 0010:__nv_drm_handle_flip_event+0x1a2/0x1f0 [nvidia_drm]"),
        ("example-app", "WARNING: CPU: 3 PID: 1234 at drivers/gpu/drm/drm_vblank.c:1234 drm_wait_one_vblank+0x1a/0x50"),
        ("example-app", "BUG: kernel NULL pointer dereference, address: 0000000000000008"),
        ("kernel", "WARNING: the example setting is deprecated"),
        ("kernel", "BUG: example counter reached 3"),
        ("kernel", "INFO: task example-app:4242 finished"),
    ];
    for (source, line) in cases {
        assert_eq!(id_of(source, line), None, "{source}: {line}");
    }
}

#[test]
fn no_data_loss_family_can_end_harmless() {
    for f in FAMILIES {
        assert!(f.floor <= f.verdict && f.verdict <= f.ceiling, "{}", f.id);
        if f.data_loss {
            assert_eq!(f.floor, Verdict::Attention, "{}", f.id);
        }
        if f.floor == Verdict::Harmless || f.verdict == Verdict::Harmless || f.ceiling == Verdict::Harmless {
            assert!(!f.data_loss, "{} can be harmless and means data loss", f.id);
        }
    }
    // A family that can rise to "needs attention" never starts out or settles at harmless (review I1).
    for f in FAMILIES.iter().filter(|f| f.ceiling == Verdict::Attention) {
        assert!(f.floor >= Verdict::Look, "{} can be harmless and also needs attention", f.id);
    }
    // The families that can still be called harmless: none can mean data loss or rise to "needs attention".
    let can_be_harmless: Vec<&str> = FAMILIES.iter().filter(|f| f.floor == Verdict::Harmless).map(|f| f.id).collect();
    assert_eq!(can_be_harmless, ["kernel_warning", "net_flap", "boot_firmware", "firewall_block", "sched_attrs", "inhibit_unsupported", "deprecated_setting"]);
    let last_loss = FAMILIES.iter().rposition(|f| f.data_loss).unwrap();
    let first_soft = FAMILIES.iter().position(|f| f.floor < Verdict::Attention).unwrap();
    assert!(last_loss < first_soft, "a data-loss family must come before every family with a lower floor");
    assert_eq!(FAMILIES.iter().filter(|f| f.data_loss).count(), 4);
}

/// Literal characters of a pattern: what is left after escapes of classes, character sets, group syntax and operators.
fn literal_chars(p: &str) -> usize {
    let mut n = 0;
    let mut chars = p.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(e) = chars.next() {
                    if !matches!(e, 'd' | 'w' | 's' | 'b' | 'D' | 'W' | 'S' | 'B') {
                        n += 1;
                    }
                }
            }
            '[' => {
                for x in chars.by_ref() {
                    if x == ']' {
                        break;
                    }
                }
            }
            '{' => {
                for x in chars.by_ref() {
                    if x == '}' {
                        break;
                    }
                }
            }
            '(' => {
                if chars.peek() == Some(&'?') {
                    chars.next();
                    chars.next();
                }
            }
            '^' | '$' | ')' | '|' | '?' | '*' | '+' | '.' => {}
            _ => n += 1,
        }
    }
    n
}

#[test]
fn every_rule_is_anchored_and_specific() {
    let mut ids = std::collections::HashSet::new();
    for f in FAMILIES {
        assert!(ids.insert(f.id), "duplicate id {}", f.id);
        assert!(!f.rules.is_empty(), "{}", f.id);
        for r in f.rules {
            assert!(r.pattern.starts_with('^'), "{}: {}", f.id, r.pattern);
            assert!(literal_chars(r.pattern) >= 12, "{} is too loose: {}", f.id, r.pattern);
            regex::Regex::new(r.pattern).unwrap_or_else(|e| panic!("{}: {e}", f.id));
        }
        for (name, text) in [("title", f.title), ("what", f.what), ("impact", f.impact)] {
            assert!(!text.is_empty() && text.chars().count() <= 300, "{} {name}", f.id);
            assert!(!text.contains('!'), "{} {name}: no exclamation marks", f.id);
            assert!(text.chars().next().unwrap().is_uppercase(), "{} {name}: sentence case", f.id);
        }
        if f.ceiling == Verdict::Harmless || f.verdict == Verdict::Harmless {
            let why = f.harmless_reason.unwrap_or_else(|| panic!("{} needs a harmless_reason", f.id));
            assert!(!why.is_empty() && why.chars().count() <= 300);
        }
    }
}

#[test]
fn the_literal_counter_counts_what_it_should() {
    assert_eq!(literal_chars(r"^abc\d+(?:de|fg)[xyz]{2}\."), 8);
}

fn all_steps(f: &Family, facts: &FindingFacts) -> Vec<Step> {
    (f.steps)(facts)
}

#[test]
fn steps_use_only_existing_step_kinds_and_valid_words() {
    let hostile = FindingFacts { programs: vec!["rm -rf ~".into()], crashed: vec!["rm -rf ~".into()], units: vec![("x; reboot".into(), true)], ..Default::default() };
    let good = FindingFacts {
        programs: vec!["example-app".into()],
        crashed: vec!["example-app".into()],
        units: vec![("example-sync.service".into(), true)],
        drives: vec![DriveFacts { device: "/dev/sda".into(), ..Default::default() }],
        usb: Some(UsbFacts {
            ports: vec![UsbPort { name: "6-4-port2".into(), logged: 7, over_current_count: Some(7), occupant: Some(Some("Example Webcam".into())) }, UsbPort { name: "7-4-port2".into(), logged: 5, over_current_count: Some(5), occupant: Some(None) }],
            hub_name: Some("Example USB-C Dock".into()),
            neighbours: vec!["Example Webcam".into()],
            one_hub_pairs: vec![("6-4-port2".into(), "7-4-port2".into())],
        }),
        ..Default::default()
    };
    for f in FAMILIES {
        for facts in [&hostile, &good, &FindingFacts::default()] {
            for step in all_steps(f, facts) {
                let texts: Vec<&str> = match &step {
                    Step::OpenPage { arg, label, .. } => vec![label.as_str(), arg.as_deref().unwrap_or("")],
                    Step::CopyCommand { text, label } => vec![text.as_str(), label.as_str()],
                    Step::DoAction { label, .. } => vec![label.as_str()],
                    Step::ByHand { text } => vec![text.as_str()],
                };
                if std::ptr::eq(facts, &hostile) {
                    for t in texts {
                        assert!(!t.contains("rm -rf") && !t.contains("reboot"), "{}: {t}", f.id);
                    }
                }
                if let Step::DoAction { action, .. } = &step {
                    match action {
                        Action::SwitchServiceOff { unit } => {
                            assert_eq!(f.id, "service_failed");
                            assert_eq!(unit, "example-sync.service");
                            assert!(std::ptr::eq(facts, &good));
                        }
                        Action::OpenCleaner => assert_eq!(f.id, "disk_full"),
                        Action::OpenUnusedApps => panic!("{} offers an action it should not", f.id),
                    }
                }
            }
        }
    }
    let sf = FAMILIES.iter().find(|f| f.id == "service_failed").unwrap();
    assert!(all_steps(sf, &good).iter().any(|s| matches!(s, Step::DoAction { action: Action::SwitchServiceOff { .. }, .. })));
    let system = FindingFacts { units: vec![("example-daemon.service".into(), false)], ..Default::default() };
    assert!(!all_steps(sf, &system).iter().any(|s| matches!(s, Step::DoAction { .. })), "a system service is never switched off from here");
}

#[test]
fn the_usb_steps_name_what_is_known_and_say_what_is_not() {
    let f = FAMILIES.iter().find(|f| f.id == "usb_overcurrent").unwrap();
    let facts = FindingFacts {
        usb: Some(UsbFacts {
            ports: vec![UsbPort { name: "6-4-port2".into(), logged: 7, over_current_count: None, occupant: Some(Some("Example Webcam".into())) }, UsbPort { name: "7-4-port2".into(), logged: 5, over_current_count: None, occupant: Some(None) }],
            hub_name: Some("Example USB-C Dock".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let text: String = (f.steps)(&facts).iter().filter_map(|s| if let Step::ByHand { text } = s { Some(text.clone()) } else { None }).collect::<Vec<_>>().join("\n");
    assert!(text.contains("Example Webcam"), "{text}");
    assert!(text.contains("7-4-port2") && text.contains("empty"), "{text}");
    assert!(text.contains("Example USB-C Dock"), "{text}");
    assert!(text.to_lowercase().contains("cable"));
    // Nothing known: still useful by hand.
    let bare = (f.steps)(&FindingFacts::default());
    assert!(bare.iter().any(|s| matches!(s, Step::ByHand { text } if text.to_lowercase().contains("unplug"))));
}

#[test]
fn a_crash_names_the_program_only_when_it_is_a_plain_word() {
    let f = FAMILIES.iter().find(|f| f.id == "crash").unwrap();
    let facts = FindingFacts { programs: vec!["example-app".into()], ..Default::default() };
    let steps = (f.steps)(&facts);
    assert!(steps.iter().any(|s| matches!(s, Step::CopyCommand { text, .. } if text == "coredumpctl info example-app")));
    assert!(steps.iter().any(|s| matches!(s, Step::OpenPage { arg: Some(a), .. } if a == "q=example-app")));
    assert!(steps.iter().any(|s| matches!(s, Step::ByHand { text } if text.contains("Programs that crashed"))));
}

#[test]
fn missing_details_are_said_plainly() {
    let none = FindingFacts::default();
    for id in ["crash", "service_failed", "disk_io"] {
        let f = FAMILIES.iter().find(|f| f.id == id).unwrap();
        let said = (f.steps)(&none).iter().any(|s| matches!(s, Step::ByHand { text } if text.contains("could not find")));
        assert!(said, "{id} is silent about what it could not find");
    }
}

#[test]
fn kernel_report_steps_only_read_or_copy() {
    use crate::diagnose::KernelOrigin;
    for id in ["kernel_warning", "kernel_fault"] {
        let f = FAMILIES.iter().find(|f| f.id == id).unwrap();
        assert!(!f.data_loss, "{id}");
        let nv = FindingFacts { kernel_origin: vec![KernelOrigin { driver: Some("nvidia-drm".into()), function: Some("__nv_drm_handle_flip_event".into()), storage: false }], ..Default::default() };
        for facts in [&nv, &FindingFacts::default()] {
            let steps = (f.steps)(facts);
            assert!(!steps.is_empty(), "{id}");
            for s in &steps {
                assert!(matches!(s, Step::ByHand { .. } | Step::CopyCommand { .. } | Step::OpenPage { .. }), "{id}: {s:?}");
            }
            let words: String = steps.iter().filter_map(|s| if let Step::ByHand { text } = s { Some(text.as_str()) } else { None }).collect::<Vec<_>>().join(" ");
            assert!(words.contains("update") || words.contains("Update"), "{id}: {words}");
            assert!(words.contains("running"), "{id}: {words}");
        }
        assert!((f.steps)(&nv).iter().any(|s| matches!(s, Step::CopyCommand { text, .. } if text.starts_with("nvidia-smi"))), "{id}");
    }
    let fault = FAMILIES.iter().find(|f| f.id == "kernel_fault").unwrap();
    assert_eq!((fault.floor, fault.ceiling), (Verdict::Look, Verdict::Attention));
    let warn = FAMILIES.iter().find(|f| f.id == "kernel_warning").unwrap();
    assert_eq!((warn.verdict, warn.floor, warn.ceiling), (Verdict::Look, Verdict::Harmless, Verdict::Look));
}
