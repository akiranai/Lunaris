use super::*;
use crate::diagnose::{DriveFacts, UsbPort};
use crate::advice::fixit::{Action, Step};
use crate::logs::normalize_for;

fn id_of(source: &str, line: &str) -> Option<&'static str> {
    family_of(source, &normalize_for(source, line)).map(|f| f.id)
}

fn verdict_of(source: &str, line: &str) -> Option<Verdict> {
    family_of(source, &normalize_for(source, line)).map(|f| f.verdict)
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
    // A part of a drive that cannot be read. `block/blk-core.c` blk_print_req_error (its table of names holds "critical
    // medium" and "critical target"); the `blk_update_request: ` and `print_req_error: ` starts are older kernels'.
    ("disk_unreadable", "kernel", "critical medium error, dev sda, sector 123456 op 0x0:(READ) flags 0x84700 phys_seg 1 prio class 2"),
    ("disk_unreadable", "kernel", "blk_update_request: critical medium error, dev sda, sector 123456 op 0x0:(READ) flags 0x0 phys_seg 1 prio class 0"),
    ("disk_unreadable", "kernel", "print_req_error: critical medium error, dev sdb, sector 123456"),
    ("disk_unreadable", "kernel", "critical medium error, dev nvme0n1, sector 123456 op 0x0:(READ) flags 0x80700 phys_seg 1 prio class 2"),
    // `drivers/scsi/scsi_logging.c` scsi_log_print_sense, words from `drivers/scsi/constants.c` and `sense_codes.h`.
    ("disk_unreadable", "kernel", "sd 0:0:0:0: [sda] tag#12 Sense Key : Medium Error [current] "),
    ("disk_unreadable", "kernel", "sd 0:0:0:0: [sda] tag#12 Add. Sense: Unrecovered read error - auto reallocate failed"),
    ("disk_unreadable", "kernel", "sd 2:0:0:0: [sdb] Add. Sense: Unrecovered read error"),
    // `drivers/nvme/host/core.c` nvme_log_error, words from `drivers/nvme/host/constants.c`.
    ("disk_unreadable", "kernel", "nvme0n1: Read(0x2) @ LBA 123456, 8 blocks, Unrecovered Read Error (sct 0x2 / sc 0x81) DNR"),
    ("disk_unreadable", "kernel", "nvme0n1: Write(0x1) @ LBA 123456, 8 blocks, Write Fault (sct 0x2 / sc 0x80) MORE DNR"),
    // `block/blk-mq.c` blk_print_req_error. A request to read, or to write with data in it (phys_seg over 0), is a real
    // failure. "Write down what you still hold" goes out as a WRITE without data, or as a FLUSH; a clean-up command
    // carries none either. USB sticks and drive cases turn those down without anything being wrong.
    ("disk_io", "kernel", "critical target error, dev sdb, sector 2048 op 0x1:(WRITE) flags 0x800 phys_seg 1 prio class 2"),
    ("disk_io", "kernel", "critical target error, dev sdb, sector 0 op 0x0:(READ) flags 0x80700 phys_seg 1 prio class 2"),
    ("disk_io", "kernel", "critical target error, dev sdb, sector 0 op 0x1:(WRITE) flags 0x20800 phys_seg 10 prio class 2"),
    ("disk_io", "kernel", "print_req_error: critical target error, dev sdb, sector 0"),
    ("drive_refused", "kernel", "critical target error, dev sdb, sector 0 op 0x1:(WRITE) flags 0x800 phys_seg 0 prio class 2"),
    ("drive_refused", "kernel", "blk_update_request: critical target error, dev sdb, sector 0 op 0x1:(WRITE) flags 0x800 phys_seg 0 prio class 0"),
    ("drive_refused", "kernel", "critical target error, dev sdb, sector 0 op 0x2:(FLUSH) flags 0x0 phys_seg 0 prio class 2"),
    ("drive_refused", "kernel", "critical target error, dev sdb, sector 2048 op 0x3:(DISCARD) flags 0x800 phys_seg 1 prio class 2"),
    ("drive_refused", "kernel", "critical target error, dev sdb, sector 2048 op 0x9:(WRITE_ZEROES) flags 0x800 phys_seg 0 prio class 2"),
    // `fs/btrfs/messages.c` __btrfs_handle_fs_error, `fs/btrfs/transaction.c`, `fs/btrfs/messages.c` _btrfs_printk.
    ("fs_error", "kernel", "BTRFS: error (device sda2) in btrfs_commit_transaction:2542: errno=-5 IO failure (Error while writing out transaction)"),
    ("fs_error", "kernel", "BTRFS: error (device dm-0 state EA) in cleanup_transaction:2036: errno=-5 IO failure"),
    ("fs_error", "kernel", "BTRFS error (device sda2 state A): cleaning up after an example: errno=-5 IO failure"),
    ("fs_error", "kernel", "BTRFS error (device sda2 state A): Transaction 1234 aborted (-EIO)"),
    ("fs_error", "kernel", "BTRFS critical (device sda2): unable to find logical 123456 length 4096"),
    ("fs_error", "kernel", "BTRFS info (device sda2 state EA): forced readonly"),
    // `fs/btrfs/disk-io.c`.
    ("fs_error", "kernel", "BTRFS warning (device sda2): checksum verify failed on logical 123456 mirror 1 wanted 0x1234abcd found 0x4321dcba level 0"),
    ("fs_error", "kernel", "BTRFS error (device sda2): bad tree block start, mirror 1 want 123456 have 0"),
    ("fs_error", "kernel", "BTRFS error (device sda2): level verify failed on logical 123456 mirror 1 wanted 1 found 0"),
    ("fs_error", "kernel", "BTRFS warning (device sda2): csum error at logical 123456 mirror 1: metadata leaf (level 0) in tree 5"),
    // `fs/btrfs/scrub.c`, shaped like the lines a scrub of a real drive wrote on 2026-12-24 (kernel 7.4); older and newer
    // kernels leave out `scrub: `, and some say `on mirror <n>` in place of the device.
    ("fs_error", "kernel", "BTRFS error (device dm-0): scrub: unable to fixup (regular) error at logical 123456 on dev /dev/mapper/example-root physical 654321"),
    ("fs_error", "kernel", "BTRFS error (device sda2): unable to fixup (regular) error at logical 123456 on dev /dev/sda2 physical 654321"),
    ("fs_error", "kernel", "BTRFS error (device sda2): scrub: unable to fixup (regular) error at logical 123456 on mirror 1"),
    ("fs_error", "kernel", "BTRFS error (device sda2): scrub: super block at physical 65536 devid 1 has bad csum"),
    ("fs_error", "kernel", "BTRFS error (device sda2): scrub: super block at physical 65536 devid 1 has bad generation 12 expect 14"),
    ("fs_error", "kernel", "BTRFS warning (device sda2): scrub: tree block 123456 mirror 1 has bad csum, has 0x1234abcd want 0x4321dcba"),
    ("fs_error", "kernel", "BTRFS warning (device sda2): scrub: tree block 123456 mirror 0 has bad generation, has 12 want 14"),
    // Put right from a good copy: nothing was lost.
    ("fs_repaired", "kernel", "BTRFS error (device sda2): scrub: fixed up error at logical 123456 on dev /dev/sda2 physical 654321"),
    ("fs_repaired", "kernel", "BTRFS error (device dm-0): scrub: fixed up error at logical 123456 on mirror 2"),
    ("fs_repaired", "kernel", "BTRFS error (device sda2): fixed up error at logical 123456 on dev /dev/sda2 physical 654321"),
    ("fs_error", "kernel", "BTRFS warning (device dm-0): scrub: checksum error at logical 123456 on dev /dev/mapper/example-root, physical 654321 root 256 inode 42 offset 0 length 4096 links 1 (path: var/lib/example/data.bin)"),
    ("fs_error", "kernel", "BTRFS warning (device sda2): checksum error at logical 123456 mirror 1 root 256 inode 42 offset 0 length 4096 links 1 (path: var/lib/example/data.bin)"),
    ("fs_error", "kernel", "BTRFS warning (device sda2): scrub: i/o error at logical 123456 on dev /dev/sda2, physical 654321 root 5 inode 42 offset 0 length 4096 links 1 (path: notes.txt)"),
    // `fs/ext4/super.c` __ext4_msg and __ext4_error, `fs/jbd2/journal.c`, `fs/jbd2/commit.c`.
    ("fs_error", "kernel", "EXT4-fs (sda1): ext4_journal_check_start: Detected aborted journal"),
    ("fs_error", "kernel", "EXT4-fs error (device sda1): ext4_journal_check_start:83: comm example-app: Detected aborted journal"),
    ("fs_error", "kernel", "EXT4-fs (sda1): warning: mounting fs with errors, running e2fsck is recommended"),
    ("fs_error", "kernel", "Aborting journal on device sda1-8."),
    ("fs_error", "kernel", "JBD2: Detected IO errors -5 while flushing file data on sda1-8"),
    ("fs_error", "kernel", "JBD2: Detected IO errors while flushing file data on dm-1-8"),
    // Out of room, not damaged: the same line with another number.
    ("disk_full", "kernel", "BTRFS: error (device sda2) in btrfs_run_delayed_refs:2214: errno=-28 No space left"),
    ("disk_full", "kernel", "BTRFS error (device sda2 state A): Transaction 1234 aborted (-ENOSPC)"),
    ("disk_full", "kernel", "BTRFS error (device dm-0): Transaction 1234 aborted (error -28)"),
    ("disk_full", "kernel", "BTRFS error (device dm-0): Transaction aborted (error -28)"),
    ("disk_full", "kernel", "BTRFS: Transaction aborted (error -28)"),
    ("fs_error", "kernel", "BTRFS error (device dm-0): Transaction 28 aborted (error -5)"),
    ("disk_full", "example-app", "write /var/lib/example/layer.tar: No space left on device"),
    ("disk_full", "rsync", "rsync: write failed on \"/run/media/maren/EXAMPLE/film.mkv\": No space left on device (28)"),
    ("disk_full", "cp", "cp: error writing '/home/maren/tmp/film.mkv': No space left on device"),
    ("disk_full", "tar", "tar: /var/tmp/example/file.bin: Cannot write: No space left on device"),
    ("disk_full", "cp", "cp: cannot copy '/tmp/film.mkv' to '/home/maren/film.mkv': No space left on device"),
    ("disk_full", "cp", "cp: error writing '/home/maren/inotify-tools/semaphore.c': No space left on device"),
    ("disk_full", "cp", "cp: error writing '/home/maren/boot/image.bin': No space left on device"),
    ("disk_full", "example-containers", "write /var/lib/example/layer.tar: no space left on device"),
    ("disk_full", "python", "OSError: [Errno 28] No space left on device: '/home/maren/film.mkv'"),
    ("disk_full", "python", "OSError: [Errno 28] No space left on device: '/tmp/film.mkv' -> '/home/maren/film.mkv'"),
    ("disk_full", "example-browser", "[4242:4242:1224/101530.123456:ERROR:base/files/file_util.cc:218] write /home/maren/.config/example/state failed: No space left on device (28)"),
    ("disk_full", "example-shop", "could not insert row 4242 into orders: No space left on device"),
    ("disk_full", "example-mail", "message queue /var/spool/example: No space left on device"),
    // `fs/ext4/inode.c` (error 28 is "no space"), `lib/libalpm/diskspace.c` and pacman's own sentence for it.
    ("disk_full", "kernel", "EXT4-fs (sda2): Delayed block allocation failed for inode 1234 at logical offset 0 with max blocks 8 with error 28"),
    ("disk_full", "pacman", "error: Partition / too full: 123456 blocks needed, 1234 blocks free"),
    ("disk_full", "packagekitd", "Partition /home too full: 123456 blocks needed, 1234 blocks free"),
    ("disk_full", "pacman", "error: failed to commit transaction (not enough free disk space)"),
    // The same words for a small part of a drive of its own, a folder kept in memory, and a limit somebody set.
    ("boot_full", "python", "OSError: [Errno 28] No space left on device: '/boot/initramfs-linux.img'"),
    ("boot_full", "example-boot", "write /boot/EFI/Linux/example.efi: no space left on device"),
    ("boot_full", "pacman", "error: Partition /boot too full: 40000 blocks needed, 1234 blocks free"),
    ("temp_full", "python", "OSError: [Errno 28] No space left on device: '/tmp/x'"),
    ("temp_full", "python", "OSError: [Errno 28] No space left on device: '/dev/shm/example/part.bin'"),
    ("temp_full", "example-containers", "mkdir /tmp/example-4242: no space left on device"),
    ("temp_full", "example-browser", "[4242:4242:1224/101530.123456:ERROR:shared_memory.cc(218)] Creating shared memory in /dev/shm/.org.example.AbCdEf failed: No space left on device (28)"),
    ("temp_full", "example-browser", "[4242:4242:1224/101530.123456:ERROR:base/memory/platform_shared_memory_region_posix.cc:218] Creating shared memory in /dev/shm/.org.example.AbCdEf failed: No space left on device (28)"),
    ("temp_full", "example-app", "Failed to write /run/user/1000/example/state: No space left on device"),
    ("temp_full", "mktemp", "mktemp: failed to create file in /tmp: No space left on device"),
    ("boot_full", "mkinitcpio", "cp: error writing '/boot/initramfs-linux.img': No space left on device"),
    ("boot_full", "limine-snapper-sync", "Failed to copy /boot/EFI/Linux/example.efi: No space left on device"),
    ("boot_full", "kernel-install", "Failed to write /efi/loader/entries/example.conf: No space left on device"),
    ("temp_full", "example-app", "Failed to write /tmp/example-4242/part.bin: No space left on device"),
    ("temp_full", "gcc", "/tmp/ccExample.s: No space left on device"),
    ("temp_full", "example-app", "fallocate: '/dev/shm/example-pool': No space left on device"),
    ("quota_full", "example-app", "write failed: Disk quota exceeded"),
    ("quota_full", "cp", "cp: error writing '/home/maren/film.mkv': Disk quota exceeded"),
    ("quota_full", "example-keys", "could not save /home/maren/.local/share/keyrings/login.keyring: Disk quota exceeded"),
    ("quota_full", "example-containers", "write /home/maren/layer.tar: disk quota exceeded"),
    ("quota_full", "kernel", "BTRFS: error (device sda2) in btrfs_run_delayed_refs:2214: errno=-122 Quota exceeded"),
    // The same words again, and no drive in sight: room on a USB connection, and the limit of watched files.
    ("usb_bandwidth", "example-camera", "VIDIOC_STREAMON: No space left on device"),
    ("usb_bandwidth", "ffmpeg", "[video4linux2,v4l2 @ 0x5581e2a0] ioctl(VIDIOC_STREAMON): No space left on device"),
    ("usb_bandwidth", "pipewire", "spa.v4l2: '/dev/video0' VIDIOC_STREAMON: No space left on device"),
    ("usb_bandwidth", "example-camera", "gst_v4l2_buffer_pool_streamon:<v4l2src0:pool0:src> error with STREAMON 28 (No space left on device)"),
    ("usb_bandwidth", "kernel", "usb 1-2: cannot submit urb 0, error -28: not enough bandwidth"),
    ("usb_bandwidth", "kernel", "usb 1-2: Not enough bandwidth for new device state."),
    ("watch_limit", "example-app", "inotify_add_watch failed: No space left on device"),
    ("watch_limit", "example-app", "inotify_add_watch(/home/maren/Documents) failed: No space left on device"),
    ("watch_limit", "example-sync", "Failed to add watch on /home/maren/Pictures: No space left on device"),
    ("watch_limit", "systemd", "Failed to add control inotify watch descriptor: No space left on device"),
    ("watch_limit", "systemd", "Failed to add /run/systemd/ask-password to directory watch: No space left on device"),
    ("watch_limit", "systemd", "example-sync.path: Failed to add watch on /home/maren/inbox: too many watches"),
    ("watch_limit", "systemd", "example-sync.path: Failed to enter waiting state: No space left on device"),
    ("watch_limit", "systemd-udevd", "sda1: Failed to add device '/dev/sda1' to watch: No space left on device"),
    ("watch_limit", "example-editor", "Error: ENOSPC: System limit for number of file watchers reached, watch '/home/maren/project'"),
    ("watch_limit", "python", "OSError: [Errno 28] inotify watch limit reached"),
    ("watch_limit", "example-indexer", "failed to watch /home/maren/project: no space left on device"),
    ("watch_limit", "example-containers", "failed to create fsnotify watcher: no space left on device"),
    ("watch_limit", "example-containers", "inotify_add_watch /home/maren/project: no space left on device"),
    ("watch_limit", "dbus-daemon", "Cannot setup inotify for '/etc/dbus-1/session.d'; error 'No space left on device'"),
    // `fs/fat/inode.c`, `fs/exfat/super.c`, `fs/ntfs3/super.c`, `fs/ntfs/super.c`, `fs/ext4/super.c`.
    ("not_safely_removed", "kernel", "FAT-fs (sdb1): Volume was not properly unmounted. Some data may be corrupt. Please run fsck."),
    ("not_safely_removed", "kernel", "exFAT-fs (sdb1): Volume was not properly unmounted. Some data may be corrupt. Please run fsck."),
    ("not_safely_removed", "kernel", "ntfs3(sdb1): volume is dirty and \"force\" flag is not set!"),
    ("not_safely_removed", "kernel", "ntfs3: Volume is dirty and \"force\" flag is not set!"),
    ("not_safely_removed", "kernel", "ntfs: (device sdb1): load_system_files(): Volume is dirty and read-only.  Run chkdsk and mount in Windows."),
    ("not_safely_removed", "kernel", "EXT4-fs (sdb1): warning: mounting unchecked fs, running e2fsck is recommended"),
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
fn a_webcam_and_a_file_watcher_are_not_called_a_drive_and_a_full_boot_is_serious() {
    use Verdict::*;
    let fam = |id: &str| FAMILIES.iter().find(|f| f.id == id).unwrap();
    for id in ["usb_bandwidth", "watch_limit"] {
        let f = fam(id);
        assert_eq!((f.floor, f.verdict, f.ceiling, f.data_loss), (Look, Look, Look, false), "{id}");
        assert!(f.what.contains("no drive is full"), "{id}: {}", f.what);
    }
    assert_eq!((fam("boot_full").floor, fam("boot_full").ceiling), (Attention, Attention));
    assert!(fam("temp_full").what.contains("memory") && !fam("temp_full").data_loss);
    for id in ["usb_bandwidth", "watch_limit", "temp_full", "boot_full", "quota_full"] {
        assert!(!fam(id).title.contains("drive"), "{id}: {}", fam(id).title);
        assert!(!(fam(id).steps)(&FindingFacts::default()).is_empty(), "{id} says nothing to do");
    }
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
        ("example-app", "inotify_add_watch(/home/maren/private) failed: Permission denied"),
        // "No space left on device" is also what the system answers for limits that have nothing to do with a drive.
        ("example-db", "FATAL: could not create semaphores: No space left on device"),
        ("example-db", "semget: No space left on device"),
        ("example-db", "could not create shared memory segment: No space left on device"),
        ("example-db", "shmget(key=5432001, size=56, 03600) failed: No space left on device"),
        ("example-app", "epoll_ctl: No space left on device"),
        ("example-app", "io_uring_register: No space left on device"),
        ("example-app", "intel_do_flush_locked failed: No space left on device"),
        ("example-compositor", "connector DP-3: Atomic commit failed: No space left on device"),
        ("example-app", "perf_event_open: No space left on device"),
        ("example-app", "openpty: No space left on device"),
        ("example-app", "unshare: unshare failed: No space left on device"),
        ("bwrap", "bwrap: Creating new namespace failed: No space left on device"),
        ("example-runner", "mkdir /sys/fs/cgroup/example: No space left on device"),
        ("example-app", "RTNETLINK answers: No space left on device"),
        ("systemd", "Failed to create cgroup /user.slice/user-1000.slice/example.scope: No space left on device"),
        ("systemd", "Failed to create /user.slice/user-1000.slice/user@1000.service/app.slice/example.scope control group: No space left on device"),
        ("systemd", "example.service: Failed to create /system.slice/example.service control group: No space left on device"),
        ("(example)", "Failed to set up mount namespacing: No space left on device"),
        ("(example)", "example.service: Failed to set up mount namespacing: /run/example: No space left on device"),
        ("systemd-modules-load", "Failed to insert module 'example': No space left on device"),
        ("systemd", "example-sync.service: Failed to create control group /system.slice/example-sync.service: No space left on device"),
        ("example-containers", "failed to create shim task: mkdir /sys/fs/cgroup/example: no space left on device"),
        ("modprobe", "modprobe: ERROR: could not insert 'example': No space left on device"),
        ("modprobe", "ERROR: could not insert 'example': No space left on device"),
        ("example-setup", "insmod: ERROR: could not insert module /usr/lib/example.ko: No space left on device"),
        ("example-app", "add_key: Disk quota exceeded"),
        // The kernel's store of keys has a limit of its own.
        ("podman", "Error: crun: create keyring `example4242`: Disk quota exceeded: OCI runtime error"),
        ("example-app", "Failed to add child key: Disk quota exceeded"),
        ("runc", "unable to join session keyring: unable to create session key: disk quota exceeded"),
        ("example-app", "could not join the session key ring: Disk quota exceeded"),
        ("kernel", "EXT4-fs (sda2): Delayed block allocation failed for inode 1234 at logical offset 0 with max blocks 8 with error 30"),
        ("example-app", "Failed to read /etc/tmpfiles.d/example.conf: no space given"),
        ("kernel", "VFS: Disk quotas dquot_6.6.0"),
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
        // Clearing free space did not work: nothing was lost.
        ("kernel", "BTRFS warning (device sda2): discard failed for extent [123, 456]: errno=-95 unknown"),
        // A scratched disc in an optical drive is not a failing drive.
        ("kernel", "critical medium error, dev sr0, sector 1234 op 0x0:(READ) flags 0x80700 phys_seg 1 prio class 2"),
        ("kernel", "BTRFS info (device sda2): scrub: started on devid 1"),
        ("kernel", "EXT4-fs (sda1): warning: maximal mount count reached, running e2fsck is recommended"),
        ("example-app", "critical medium error, dev sda, sector 123456"),
        ("example-app", "Volume was not properly unmounted"),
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
    assert_eq!(FAMILIES.iter().filter(|f| f.data_loss).count(), 6);
}

#[test]
fn the_signs_of_a_failing_drive_need_attention_and_an_unclean_removal_is_only_worth_a_look() {
    let mut seen = 0;
    for (id, source, line) in REAL.iter().filter(|(id, _, _)| matches!(*id, "fs_error" | "disk_unreadable" | "disk_io")) {
        let f = family_of(source, &normalize_for(source, line)).unwrap();
        assert!(f.verdict == Verdict::Attention && f.data_loss, "{id}: {line}");
        seen += 1;
    }
    assert!(seen > 40, "{seen}");
    for id in ["not_safely_removed", "fs_repaired", "drive_refused"] {
        let f = FAMILIES.iter().find(|f| f.id == id).unwrap_or_else(|| panic!("{id}"));
        assert_eq!((f.floor, f.verdict, f.ceiling, f.data_loss), (Verdict::Look, Verdict::Look, Verdict::Look, false), "{id}");
    }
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
