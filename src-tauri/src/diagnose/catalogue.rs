//! The built-in catalogue (version 7): families of log messages, each with a matcher, a verdict with a floor and a
//! ceiling, plain words for what it is and what it can lead to, and steps. This is data: the table's order is the
//! severity, and the first family that matches wins, so every family that can mean data loss comes first.
//!
//! The matchers run on the normalised message (`logs::normalize`: numbers, times, addresses and hex are placeholders
//! such as `<n>` and `<hex>`), so a pattern spells a number as `<n>`. A family that can mean data loss has the floor
//! "needs attention": nothing the later rules do can lower it, and it never has a harmless level.
//!
//! Steps are built from read-only facts only and use the step kinds the fix-it assistant already has (open a page,
//! copy a command, an existing action) plus "by hand", which has no button.

use super::{FindingFacts, Need, UsbFacts, Verdict};
use crate::advice::fixit::{act, by_hand, copy, page, service_steps, valid_word, Action, Page, Step};
use regex::Regex;
use std::sync::OnceLock;

pub enum Source {
    /// The kernel's own messages.
    Kernel,
    Any,
    /// Compares the last `/`-part of the source (a program may log under its path).
    OneOf(&'static [&'static str]),
}

pub struct Rule {
    pub source: Source,
    /// A regex on `GroupDetail.norm`; starts with `^`.
    pub pattern: &'static str,
}

pub struct Family {
    pub id: &'static str,
    pub title: &'static str,
    pub rules: &'static [Rule],
    pub verdict: Verdict,
    pub floor: Verdict,
    pub ceiling: Verdict,
    pub data_loss: bool,
    pub raise_when_repeated: bool,
    pub startup_only: bool,
    pub needs: &'static [Need],
    pub what: &'static str,
    pub impact: &'static str,
    pub harmless_reason: Option<&'static str>,
    pub steps: fn(&FindingFacts) -> Vec<Step>,
}

const fn k(pattern: &'static str) -> Rule {
    Rule { source: Source::Kernel, pattern }
}
const fn any(pattern: &'static str) -> Rule {
    Rule { source: Source::Any, pattern }
}
const fn one(sources: &'static [&'static str], pattern: &'static str) -> Rule {
    Rule { source: Source::OneOf(sources), pattern }
}

use Verdict::{Attention as A, Harmless as H, Look as L};

// "No space left on device" is the system's answer for a full drive and for a dozen limits that have nothing to do
// with one. A path counts only when it is the one absolute path in the line, so a copy from /tmp to a full drive
// stays about the drive. The path can come before the words or after them, and a program's own log prefix can hold a
// slash too (`1224/101530`, `base/files/file_util.cc`): that is no absolute path.
macro_rules! full_before {
    ($places:literal) => {
        any(concat!(r"^(?:(?:[^/]|[\w.~>-]/)*[^/\w.~>-])?/(?:", $places, r")(?:/[^\s'\x22:]*)?(?:[^/\w.-][^/]*)?[Nn]o space left on device"))
    };
}
macro_rules! full_after {
    ($places:literal) => {
        any(concat!(r"^(?:[^/]|[\w.~>-]/)*[Nn]o space left on device[^/]*[^/\w.~>-]/(?:", $places, r")(?:/[^\s'\x22:]*)?(?:[^/\w.-][^/]*)?$"))
    };
}

/// What most of the plain notes share: harmless, and it stays that.
const NOTE: Family = Family { id: "", title: "", rules: &[], verdict: H, floor: H, ceiling: H, data_loss: false, raise_when_repeated: false, startup_only: false, needs: &[], what: "", impact: "", harmless_reason: None, steps: steps_none };
/// Worth a look, however often it comes.
const LOOK: Family = Family { verdict: L, floor: L, ceiling: L, ..NOTE };

// Drivers from outside the kernel that are common and known (`<n>` stands for the digits in a name): graphics cards,
// virtual machines, ZFS, Wi-Fi and network chips, game controllers, keyboards, cameras, sensors and laptops.
macro_rules! known_drivers {
    () => {
        r"nvidia(?:_(?:drm|modeset|uvm|peermem|fs))?|amdgpu|vbox(?:drv|netflt|netadp|pci|guest|sf|video)|vmmon|vmnet|zfs|spl|v<n>l<n>loopback|evdi|kvmfr|vendor_reset|wl|r<n>(?:au|bu|cu|eu)?|rtl?<n>\w*|rtw\w*|<n>(?:au|bu|cu|eu|x<n>bu)|hid_xpadneo|xone_\w+|xpad|razer\w+|ddcci(?:_backlight)?|acpi_call|bbswitch|tuxedo_\w+|clevo_\w+|system<n>(?:_\w+)?|zenpower|zenergy|nct<n>|it<n>|ryzen_smu|msi_ec|apfs"
    };
}

/// One line of Xorg's that is a note, up to the next `\n` (written out, as the login helper does), or the indented line
/// that goes on with one.
macro_rules! xorg_note {
    () => {
        r#"(?:\((?:II|\*\*|==|--)\)(?:[\s"](?:[^\\]|\\[^n])*)?|\\t(?:[^\\]|\\[^n])*)"#
    };
}

pub const FAMILIES: &[Family] = &[
    Family {
        id: "fs_error",
        title: "Damaged files on a drive",
        rules: &[
            k(r"^BTRFS (?:error|warning|critical) \(device [^)]+\): .{0,80}(?:csum failed|transid verify failed|checksum verify failed|level verify failed|bad tree block|corrupt|bdev \S+ errs: wr <n>)"),
            k(r"^BTRFS (?:error|warning) \(device [^)]+\): (?:scrub: )?(?:unable to fixup \([a-z]+\) error|checksum error|csum error|i/o error) at logical <n>"),
            k(r"^BTRFS (?:error|warning) \(device [^)]+\): (?:scrub: )?(?:super block at physical <n> devid <n>|tree block <n> mirror <n>) has bad "),
            // `BTRFS: error (device …) in <function>:<line>: errno=-5 IO failure`: the drive could not be written to.
            k(r"^BTRFS:? error \(device [^)]+\):? .{0,120}errno=-<n>"),
            k(r"^BTRFS error \(device [^)]+\): Transaction (?:<n> )?aborted \("),
            k(r"^BTRFS critical \(device [^)]+\): "),
            k(r"^BTRFS [a-z]+ \(device [^)]+\): forced readonly"),
            k(r"^EXT<n>-fs error \("),
            k(r"^EXT<n>-fs \([^)]+\): .{0,60}Detected aborted journal"),
            k(r"^EXT<n>-fs \([^)]+\): warning: mounting fs with errors"),
            k(r"^Aborting journal on device \S+"),
            k(r"^JBD<n>: Detected IO errors (?:-?<n> )?while flushing file data on"),
            k(r"^[A-Za-z]+<n>-fs \([^)]+\): Remounting filesystem read-only"),
            k(r"^XFS \([^)]+\): .{0,60}[Cc]orruption detected"),
            // `fs/fat/misc.c`, `fs/exfat/misc.c`: a USB stick or a memory card whose own bookkeeping does not add up.
            k(r"^(?:ex)?FAT-fs \([^)]+\): (?:error, |Filesystem has been set read-only)"),
        ],
        verdict: A,
        floor: A,
        ceiling: A,
        data_loss: true,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[Need::Drive],
        what: "The way files are stored on a drive (its file system) has been found damaged, or has recorded errors on it (the numbers in the line say which kind), or the computer switched the drive to read-only to protect it.",
        impact: "If left alone, files can be lost or become unreadable, and saving to that drive may stop working. Back up what matters now, before anything else.",
        harmless_reason: None,
        steps: steps_fs_error,
    },
    Family {
        id: "disk_unreadable",
        title: "Part of a drive can no longer be read or written",
        rules: &[
            k(r"^(?:(?:blk_update_request|print_req_error): )?critical medium error, dev (?:sd|nvme|mmcblk|vd[a-z]|dm-<n>|md<n>)"),
            k(r"^sd \S+ \[sd[a-z]+\] (?:tag#<n> )?(?:Sense Key : Medium Error|Add\. Sense: Unrecovered read error)"),
            k(r"^nvme\S+: .{0,60}@ LBA <n>, <n> blocks, (?:Unrecovered Read Error|Write Fault)"),
        ],
        verdict: A,
        floor: A,
        ceiling: A,
        data_loss: true,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[Need::Drive],
        what: "The drive itself says that a part of it failed: it could not read back, or could not write, what belongs there, even after trying again. This is one of the clearest signs that a drive is wearing out or damaged.",
        impact: "What was stored in that part may be lost, and more parts can follow without warning. Back up what matters now, before anything else.",
        harmless_reason: None,
        steps: steps_disk_io,
    },
    Family {
        id: "disk_io",
        title: "A drive could not be read or written",
        rules: &[
            k(r"^(?:blk_update_request: )?I/O error, dev (?:sd|nvme|mmcblk|vd[a-z]|dm-<n>|md<n>)"),
            k(r"^(?:(?:blk_update_request|print_req_error): )?critical target error, dev (?:sd|nvme|mmcblk|vd[a-z]|dm-<n>|md<n>)"),
            k(r"^Buffer I/O error on dev (?:sd|nvme|mmcblk|vd[a-z]|dm-<n>|md<n>)"),
            k(r"^nvme nvme<n>: (?:I/O .{0,60}timeout|.{0,30}aborting|controller is down|Abort status)"),
            k(r"^ata<n>(?:\.<n>)?: failed command: "),
            one(&["smartd"], r"^Device: /dev/\S+.{0,60}(?:FAILED SMART|Failed SMART|BACK UP DATA NOW|[Ff]ailing|Currently unreadable|Offline uncorrectable)"),
        ],
        verdict: A,
        floor: A,
        ceiling: A,
        data_loss: true,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[Need::Drive],
        what: "The computer asked a drive to read or write something and the drive failed or took too long to answer. A failing drive, or a loose cable to it, usually shows up this way first. A drive unplugged while it was in use logs the same thing.",
        impact: "A failing drive can lose files without warning, and the trouble usually gets worse. Back up what matters now, then look at the drive's health on the Drives page.",
        harmless_reason: None,
        steps: steps_disk_io,
    },
    Family {
        id: "drive_wake_failed",
        title: "A drive did not wake up properly",
        // The first word is the driver: drives, the controllers they hang on, and memory cards.
        rules: &[k(r"^(?:sd|nvme|ahci|[ps]?ata_\w+|scsi\w*|uas|usb-storage|mmc\S*|sdhci\S*|rtsx_\S+|virtio_(?:blk|scsi)|mpt<n>sas|megaraid_sas|ufshcd\S*|vmd) \S+: PM: failed to (?:resume|restore|thaw)(?: \w+)?: error -?<n>")],
        verdict: A,
        floor: A,
        ceiling: A,
        data_loss: true,
        what: "After sleep, the system could not switch on a drive again, or the part of the computer that drives are connected to.",
        impact: "What is on that drive may be out of reach until the computer is restarted, and work saved to it since then may be lost.",
        steps: steps_drive_wake_failed,
        ..NOTE
    },
    Family {
        id: "disk_full",
        title: "A drive ran out of room",
        rules: &[
            any(r"^.{0,200}[Nn]o space left on device"),
            k(r"^BTRFS:? error \(device [^)]+\):? .{0,120}errno=-<n> No space left"),
            k(r"^BTRFS(?: error \(device [^)]+\))?: Transaction (?:<n> )?aborted \(-ENOSPC\)"),
            k(r"^EXT<n>-fs \([^)]+\): Delayed block allocation failed .{0,120} with error ENOSPC"),
            // pacman looks at the room on each partition before it installs anything.
            any(r"^.{0,200}\bPartition /\S* too full: <n> blocks needed"),
            any(r"^.{0,200}\bnot enough free disk space\b"),
        ],
        verdict: A,
        floor: A,
        ceiling: A,
        data_loss: true,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "A program tried to save something and the drive had no room left for it.",
        impact: "Saves fail, so work that was not saved can be lost, and an update can stop half-way and leave things broken. Make room soon.",
        harmless_reason: None,
        steps: steps_disk_full,
    },
    Family {
        id: "quota_full",
        title: "A space limit was reached",
        rules: &[any(r"^.{0,200}[Dd]isk quota exceeded"), k(r"^BTRFS:? error \(device [^)]+\):? .{0,120}errno=-<n> Quota exceeded")],
        verdict: A,
        floor: A,
        ceiling: A,
        data_loss: true,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "A program tried to save something, but the space that this person or this folder is allowed to use was used up. There can still be room on the drive itself.",
        impact: "Saves fail there, so work that was not saved can be lost. Make room in that place, or have the limit raised.",
        harmless_reason: None,
        steps: steps_quota_full,
    },
    Family {
        id: "hw_error_uncorrected",
        title: "A hardware error that could not be repaired",
        rules: &[
            k(r"^.{0,80}AER: (?:Multiple )?Uncorrect(?:ed|able) \("),
            k(r"^.{0,80}PCIe Bus Error: severity=(?:Uncorrect(?:ed|able)|Fatal)"),
            k(r"^EDAC (?:[a-z_]+ )?MC<n>: .{0,20}\bUE\b"),
            // `arch/x86/kernel/cpu/mce/core.c` (`<uncorrected>`: see `logs::normalize_for`), `drivers/edac/mce_amd.c`
            // ("deferred" is an error that could not be put right and has not done harm yet), `drivers/firmware/efi/cper.c`
            // and `mm/memory-failure.c`.
            k(r"^mce: \[Hardware Error\]: CPU <n>: Machine Check(?: Exception)?: \S+ Bank <n>: <uncorrected>$"),
            k(r"^mce: \[Hardware Error\]: CPU <n>: Machine Check Exception: "),
            k(r"^mce: \[Hardware Error\]: Machine check: \S"),
            k(r"^\[Hardware Error\]: (?:System Fatal error|Uncorrected, software (?:restartable|containable) error|Deferred error, no action required)"),
            k(r"^\[Hardware Error\]: CPU:<n> \([^)]*\) MC<n>_STATUS\[[^\]]*\bUE\b"),
            k(r"^\{<n>\}\[Hardware Error\]: event severity: (?:fatal|recoverable)"),
            k(r"^Memory failure: <hex>: (?:recovery action for|Sending SIGBUS to|forcibly killing|unhandlable page|memory outside kernel control)"),
        ],
        verdict: A,
        floor: A,
        ceiling: A,
        data_loss: true,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "A part inside the computer (the processor, the memory, or the connection to a card or a drive) reported an error that it could not repair.",
        impact: "Damaged data can reach memory or a drive, which can corrupt files or crash programs. If it comes back, back up what matters and have the hardware checked.",
        harmless_reason: None,
        steps: steps_hw_error,
    },
    Family {
        id: "boot_full",
        title: "The place for the start-up files ran out of room",
        rules: &[full_before!("boot|efi"), full_after!("boot|efi"), any(r"^.{0,200}\bPartition /(?:boot|efi)\S* too full: <n> blocks needed")],
        verdict: A,
        floor: A,
        ceiling: A,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "Something the computer needs to start could not be saved in /boot or /efi, because there was no room left. That place is often a small part of the drive of its own, so the rest of the drive can still have plenty of room.",
        impact: "An update can have stopped half-way, and the computer may not start next time. Make room there before you restart it.",
        harmless_reason: None,
        steps: steps_boot_full,
    },
    Family {
        id: "thermal_critical",
        title: "A part reached its safe temperature limit",
        rules: &[any(r"^.{0,60}[Cc]ritical temperature reached")],
        verdict: A,
        floor: A,
        ceiling: A,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "A part got hot enough that the computer treats it as dangerous.",
        impact: "The computer switches itself off to protect the part, and anything not saved is lost. Dust, a blocked vent or a stopped fan are the usual causes.",
        harmless_reason: None,
        steps: steps_thermal,
    },
    Family {
        id: "firewall_failed",
        title: "The firewall did not start, or stopped with an error",
        // By the file's name, or by the words these services are called with.
        rules: &[
            one(&["systemd"], r"^(?:ufw|firewalld|nftables|ip(?:<n>)?tables|netfilter-persistent)\.service: (?:Failed with result '|Main process exited, code=|Start request repeated too quickly|Scheduled restart job|[\w-]+ operation timed out)"),
            one(&["systemd"], r"^(?:Failed to start|Timed out starting|Dependency failed for) (?:(?:ufw|firewalld|nftables|ip(?:<n>)?tables|netfilter-persistent)\.service\b|CLI Netfilter Manager|Uncomplicated firewall|firewalld - dynamic firewall daemon|Netfilter Tables|IPv<n> (?:Packet Filtering Framework|firewall with ip))"),
        ],
        verdict: A,
        floor: A,
        ceiling: A,
        needs: &[Need::Service],
        what: "The service that sets up the firewall (the guard that decides which network traffic may come in) failed.",
        impact: "Until it runs again, the computer can be without that guard: other devices on the network may then reach programs on it that the firewall would have kept from them.",
        steps: steps_service,
        ..NOTE
    },
    Family {
        id: "gpu_lost",
        title: "The computer lost its connection to the graphics card",
        rules: &[k(r"^NVRM: .{0,200}\bfallen off the bus"), k(r"^amdgpu \S+: (?:amdgpu: )?device lost from bus")],
        verdict: A,
        floor: A,
        ceiling: A,
        what: "The graphics card stopped answering altogether, and the system can no longer reach it.",
        impact: "The screen can stay black or frozen until the computer is switched off, and unsaved work is lost. If it comes back, the card, its power cable or its place on the main board is the usual cause.",
        steps: steps_gpu_lost,
        ..NOTE
    },
    Family {
        id: "kernel_fault",
        title: "The system's core hit a serious fault",
        rules: &[
            k(r"^(?:watchdog: )?BUG: (?:kernel NULL pointer dereference|unable to handle (?:kernel|page fault)|soft lockup - CPU#<n> stuck|scheduling while atomic|Bad page state|workqueue lockup)"),
            k(r"^kernel BUG at \S+:<n>"),
            k(r"^Oops: (?:<n> \[#<n>\]|general protection fault|invalid opcode: <n> \[#<n>\])"),
            k(r"^invalid opcode: <n> \[#<n>\]"),
            k(r"^general protection fault(?:, probably for non-canonical address)?.{0,80}\[#<n>\]"),
        ],
        verdict: A,
        floor: L,
        ceiling: A,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "The kernel (the core of the system, which runs the drivers for every part) ran into an error it could not handle, and wrote a report of where it happened. Such faults usually come from a driver; the report names the part of the kernel or the driver it was in.",
        impact: "What that part was doing stopped, and the computer can act oddly, freeze or lose unsaved work until it is restarted. If it comes back, a driver or the kernel needs an update.",
        harmless_reason: None,
        steps: steps_kernel_fault,
    },
    Family {
        id: "gpu_reset",
        title: "The graphics card stopped responding or reported a fault",
        rules: &[
            k(r"^amdgpu \S+: (?:amdgpu: )?(?:\[drm\] )?(?:\*ERROR\* )?(?:ring \S+ timeout|Ring \S+ reset failed|GPU reset|GPU Recovery Failed)"),
            k(r"^amdgpu \S+: (?:amdgpu: )?\[[\w<>]+\] (?:retry |no-retry )?page fault \(src_id:"),
            k(r"^xe \S+: \[drm\] .{0,60}Timedout job: "),
            k(r"^\[drm:amdgpu_job_timedout"),
            k(r"^NVRM: Xid \(PCI:"),
            k(r"^i<n> \S+: (?:\[drm\] )?GPU HANG"),
            k(r"^nouveau \S+: .{0,40}\bfault\b"),
        ],
        verdict: L,
        floor: L,
        ceiling: A,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "The graphics driver (the software that runs the graphics card) had to reset the card because it stopped answering, or reported a fault. NVIDIA's driver logs every fault this way (an \"Xid\" line), and many of those come from a single program, not the card. The line names which driver it was.",
        impact: "The screen can freeze or flicker, and a game or program using the card can close and lose its unsaved work. Resets that keep coming point at the driver, heat or a failing card.",
        harmless_reason: None,
        steps: steps_gpu,
    },
    Family {
        id: "oom",
        title: "The computer ran out of memory",
        rules: &[
            k(r"^(?:Memory cgroup out of memory|Out of memory): Killed process"),
            k(r"^oom-kill:constraint="),
            k(r"^oom_reaper: reaped process"),
            one(&["systemd-oomd"], r"^Killed \S+ due to memory"),
        ],
        verdict: L,
        floor: L,
        ceiling: A,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "The computer had no free memory left, so it ended a program to keep running.",
        impact: "The program that was ended loses whatever it had not saved. If it keeps happening, close big programs or add memory.",
        harmless_reason: None,
        steps: steps_oom,
    },
    Family {
        id: "hw_error_corrected",
        title: "A part reported a hardware error",
        rules: &[
            k(r"^.{0,80}AER: (?:Multiple )?Correct(?:ed|able) error"),
            k(r"^.{0,80}PCIe Bus Error: severity=Correct(?:ed|able)"),
            k(r"^EDAC (?:[a-z_]+ )?MC<n>: .{0,20}\bCE\b"),
            k(r"^mce: \[Hardware Error\]: Machine check events logged"),
            k(r"^mce: \[Hardware Error\]: CPU <n>: Machine Check: "),
            k(r"^\[Hardware Error\]: Corrected error, no action required"),
            k(r"^\{<n>\}\[Hardware Error\]: event severity: (?:corrected|info)"),
        ],
        verdict: L,
        floor: L,
        ceiling: A,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "A part inside the computer (the processor, the memory, or the connection to a card or a drive) reported an error. Usually the part corrected it by itself; a line that only says a machine check was logged does not say either way.",
        impact: "One of these now and then is usually fine, but many of them can come before errors that cannot be fixed. If they pile up, back up what matters and have the hardware checked.",
        harmless_reason: None,
        steps: steps_hw_error,
    },
    Family {
        id: "thermal_throttle",
        title: "A part slowed down to cool off",
        rules: &[k(r"^(?:mce: )?CPU<n>: (?:Core|Package) temperature (?:is )?above threshold, cpu clock (?:is )?throttled")],
        verdict: L,
        floor: L,
        ceiling: A,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "The processor got too warm and lowered its speed on purpose.",
        impact: "Everything feels slower while it lasts. If it keeps happening it can grow into sudden shut-downs. Dust and blocked vents are the usual cause.",
        harmless_reason: None,
        steps: steps_thermal,
    },
    Family {
        id: "display_late",
        title: "The screen did not get a picture in time",
        rules: &[
            k(r"^\[drm:nv_drm_\w+ \[nvidia_drm\]\] \*ERROR\* .{0,80}Flip event timeout on head <n>"),
            k(r"^(?:\S+ \S+: )?\[drm.{0,100}\*ERROR\* \[(?:CRTC|CONNECTOR|PLANE):<n>:[^\]]*\] (?:flip_done|cleanup_done|commit wait) timed out"),
            k(r"^(?:\S+ \S+: )?\[drm.{0,100}\*ERROR\* (?:uncleared )?(?:(?:CPU )?[Pp]ipe \w (?:FIFO )?underrun|(?:pch )?fifo underrun on p)"),
        ],
        what: "The graphics driver waited for a new picture to reach the screen, and it came too late or not at all.",
        impact: "You can see a short freeze, a flicker or a black screen. Your files are not affected. If it keeps happening, the graphics driver, the cable or a very high refresh rate is the usual cause.",
        steps: steps_display_late,
        ..LOOK
    },
    Family {
        id: "gpu_memory",
        title: "The graphics driver ran short of memory",
        rules: &[
            k(r"^\[drm:nv_drm_\w+ \[nvidia_drm\]\] \*ERROR\* .{0,80}Failed to allocate NVKMS (?:video )?memory for GEM object"),
            k(r"^(?:\S+ \S+: )?\[drm.{0,100}\*ERROR\* Not enough memory for command submission"),
        ],
        what: "A program asked the graphics driver for memory, and there was not enough free at that moment.",
        impact: "That program can show a wrong picture, get slow or close. Your files are not affected. If it keeps happening, close games and other programs that use the graphics card a lot.",
        steps: steps_oom,
        ..LOOK
    },
    Family {
        id: "page_alloc",
        title: "The system was short of free memory for a moment",
        rules: &[k(r"^.{1,60}: page allocation (?:failure: order:<n>, mode:|stalls for <n>ms, order:)")],
        what: "The kernel (the core of the system) needed a piece of memory at once, while it worked for the program named at the start of the line, and none was free just then.",
        impact: "Usually it is tried again and you notice nothing. Sometimes the sound stutters, a picture is late or a download breaks off. If it comes often, close big programs or add memory.",
        steps: steps_oom,
        ..LOOK
    },
    Family {
        id: "sleep_failed",
        title: "The computer could not go to sleep",
        rules: &[
            k(r"^(?:PM: )?Freezing \S.{0,60} (?:failed|aborted) after <n>\.<n> seconds"),
            k(r"^PM: (?:Some devices failed to suspend|Device \S+ failed to (?:suspend|freeze)|(?:late |noirq )?suspend of devices failed)"),
            k(r"^\S+ \S+: PM: failed to (?:suspend|freeze)(?: \w+)?: error -?<n>"),
            one(&["systemd-sleep"], r"^Failed to put system to sleep\. System resumed again: "),
        ],
        what: "The computer was told to sleep. A program or a device did not get ready in time, or woke it up again at once.",
        impact: "The computer stayed on. A laptop in a closed bag can then get hot and use up its battery.",
        steps: steps_sleep_failed,
        ..LOOK
    },
    Family {
        id: "wake_failed",
        title: "A device did not wake up properly",
        rules: &[k(r"^\S+ \S+: PM: failed to (?:resume|restore|thaw)(?: \w+)?: error -?<n>"), k(r"^PM: Device \S+ failed to (?:resume|restore|thaw)")],
        ceiling: A,
        what: "After sleep, the system could not switch a device on again. The line starts with the device's name.",
        impact: "That device may not work until the computer is restarted. If it is a drive, save your work to another one and restart soon.",
        steps: steps_wake_failed,
        ..LOOK
    },
    Family {
        id: "usb_overcurrent",
        title: "A USB socket cut its power",
        rules: &[k(r"^usb (?:usb)?<n>(?:[-.]<n>)*-port<n>: over-current (?:condition|change)")],
        verdict: L,
        floor: L,
        ceiling: A,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[Need::Usb],
        what: "A USB socket drew more power than it should, so the computer cut the power to it to protect itself.",
        impact: "Whatever is plugged in there drops out, and a faulty cable or device that shorts out can get hot. Unplug it and try another cable before using it again.",
        harmless_reason: None,
        steps: steps_usb_overcurrent,
    },
    Family {
        id: "usb_unstable",
        title: "A USB device keeps dropping out",
        rules: &[
            k(r"^usb (?:usb)?<n>(?:[-.]<n>)*: (?:device descriptor read/\S+, error|device not accepting address <n>, error|unable to enumerate USB device)"),
            k(r"^usb <n>(?:[-.]<n>)*: reset [A-Za-z+-]+ USB device number"),
            // `drivers/usb/core/hub.c` writes these about the socket, not about the device.
            k(r"^usb \S+-port<n>: (?:unable to enumerate USB device|Cannot enable\. Maybe the USB cable is bad|connect-debounce failed)"),
            k(r"^usb <n>(?:[-.]<n>)*: (?:unable to read config index <n> descriptor/|can't read configurations, error|can't set config #<n>, error|Device not responding to setup )"),
        ],
        verdict: L,
        floor: L,
        ceiling: A,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[Need::Usb],
        what: "The computer lost contact with a USB device, or could not start talking to it.",
        impact: "The device can disconnect while you use it, and a drive that disappears in the middle of saving can lose that file. A loose or worn cable or socket is the usual cause.",
        harmless_reason: None,
        steps: steps_usb_unstable,
    },
    Family {
        id: "usb_bandwidth",
        title: "A USB connection was too busy for one more device",
        rules: &[any(r"^.{0,200}STREAMON\b.{0,40}No space left on device"), k(r"^usb \S+: cannot submit urb <n>, error -<n>: not enough bandwidth"), k(r"^(?:usb|xhci_hcd) \S+: Not enough bandwidth for (?:new device state|altsetting)")],
        verdict: L,
        floor: L,
        ceiling: L,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "A camera or a sound device asked for more of the USB connection than was left, because other devices share it. The \"space\" in the message is room on that connection: no drive is full.",
        impact: "The picture or the sound does not start. Your files are not affected.",
        harmless_reason: None,
        steps: steps_usb_bandwidth,
    },
    Family {
        id: "fs_repaired",
        title: "A damaged spot on a drive was repaired",
        rules: &[k(r"^BTRFS (?:error|warning) \(device [^)]+\): (?:scrub: )?fixed up error at logical <n>")],
        verdict: L,
        floor: L,
        ceiling: L,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[Need::Drive],
        what: "A check of a drive found a spot where the data was no longer what had been written, and put it right from a second, good copy.",
        impact: "It was repaired and nothing was lost. If it keeps happening, the drive or its cable may be starting to fail: look at the drive's health on the Drives page.",
        harmless_reason: None,
        steps: steps_open_drives,
    },
    Family {
        id: "drive_refused",
        title: "A drive turned down a request",
        rules: &[k(r"^(?:(?:blk_update_request|print_req_error): )?critical target error, dev (?:sd|nvme|mmcblk|vd[a-z]|dm-<n>|md<n>)")],
        verdict: L,
        floor: L,
        ceiling: L,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[Need::Drive],
        what: "The computer asked a drive to finish writing what it still held in its own memory, or to clear space that is no longer used, and the drive answered that it cannot do that. USB sticks and some drive cases do this often.",
        impact: "Usually nothing is lost: no file was being read or written by that request. To be safe, unmount such a drive before you unplug it. If it is a drive inside the computer, look at its health on the Drives page.",
        harmless_reason: None,
        steps: steps_drive_refused,
    },
    Family {
        id: "not_safely_removed",
        title: "A drive was not safely removed",
        rules: &[
            k(r"^(?:ex)?FAT-fs \([^)]+\): Volume was not properly unmounted"),
            k(r"^ntfs<n>(?:\([^)]+\))?: .{0,40}[Vv]olume is dirty"),
            k(r"^ntfs: \(device [^)]+\): .{0,60}Volume is dirty"),
            k(r"^EXT<n>-fs \([^)]+\): warning: mounting unchecked fs"),
            k(r"^hfsplus: Filesystem was not cleanly unmounted"),
            one(&["ntfs-3g"], r"^(?:Metadata kept in Windows cache|Windows is hibernated), refused to mount"),
        ],
        verdict: L,
        floor: L,
        ceiling: L,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[Need::Drive],
        what: "The last time this drive was used, it was unplugged or the computer went off before the system had finished with it. The drive keeps a mark of that until it is checked. Windows can leave the same mark when its fast start-up is on.",
        impact: "Usually nothing is lost. A file that was being saved at that moment can be incomplete, and some drives open for reading only, or not at all, until they are checked.",
        harmless_reason: None,
        steps: steps_not_safely_removed,
    },
    Family {
        id: "crash",
        title: "A program crashed",
        rules: &[
            one(&["systemd-coredump"], r"^Process <n> \([^)]+\) of user <n> dumped core"),
            k(r"^\S+\[<n>\]: segfault at "),
            k(r"^traps: \S+\[<n>\] general protection fault"),
        ],
        verdict: L,
        floor: L,
        ceiling: A,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[Need::Program],
        what: "A program stopped suddenly because it did something it was not allowed to do, and the system kept a crash report.",
        impact: "Whatever it had not saved is gone. If the same program crashes again and again, a broken setting, an add-on or a bad update is the usual cause.",
        harmless_reason: None,
        steps: steps_crash,
    },
    Family {
        id: "temp_full",
        title: "A temporary folder ran out of room",
        rules: &[full_before!("tmp|dev/shm|run/user"), full_after!("tmp|dev/shm|run/user")],
        verdict: A,
        floor: L,
        ceiling: A,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "A program tried to save something in /tmp, /dev/shm or /run/user and there was no room left. On most systems these folders are kept in memory and have a limit of their own, so this does not mean that a drive is full.",
        impact: "What the program was doing stopped half-way. Large files left there also take up memory.",
        harmless_reason: None,
        steps: steps_temp_full,
    },
    Family {
        id: "watch_limit",
        title: "Too many files are being watched for changes",
        rules: &[
            any(r"^(?:[^/]*[\s(:])?inotify(?:_\w+)?(?:[\s():,].{0,200})?[Nn]o space left on device"),
            any(r"^.{0,200}\b(?i:failed to|unable to|cannot|could not|couldn't) (?:add|create|set up|start|establish)(?: an?| the| new| file| directory| control inotify| fsnotify)* watch(?:es|er|ers)?\b.{0,200}(?:[Nn]o space left on device|too many watches)"),
            any(r"^.{0,200}\b(?i:failed to|unable to|cannot|could not|couldn't) watch .{0,200}[Nn]o space left on device"),
            any(r"^.{0,200} to (?:directory )?watch: No space left on device"),
            any(r"^.{0,200}\.path: Failed to enter waiting state: No space left on device"),
            any(r"^.{0,200}(?:number of file watchers|inotify watch limit) reached"),
            any(r"^.{0,200}ENOSPC: no space left on device, watch "),
        ],
        verdict: L,
        floor: L,
        ceiling: L,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "A program can ask the system to tell it when a file changes. There is a limit to how many files can be watched at the same time, and it was reached. The \"space\" in the message is that limit: no drive is full.",
        impact: "The program does not notice some changes to files until it is started again. The files themselves are not affected.",
        harmless_reason: None,
        steps: steps_watch_limit,
    },
    Family {
        id: "hung_task",
        title: "A program was stuck waiting for the system",
        rules: &[k(r"^INFO: task \S+:<n> blocked for more than <n> seconds")],
        verdict: L,
        floor: L,
        ceiling: L,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "A program waited minutes for the system to finish something for it, and the kernel (the core of the system) wrote where it was stuck. A slow, failing or unplugged drive, or a network drive that went away, is the most common cause; a hanging driver is another.",
        impact: "The program froze for that time and may have lost what it was saving. If it keeps happening, look at the drives first.",
        harmless_reason: None,
        steps: steps_hung_task,
    },
    Family {
        id: "kernel_warning",
        title: "The system's core reported an internal warning",
        rules: &[k(r"^WARNING: (?:CPU: <n> PID: <n> at )?\S+:(?:<n>|\d+)(?: at)? [\w.<>]+\+<hex>/<hex>")],
        verdict: L,
        floor: H,
        ceiling: L,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "The kernel (the core of the system) noticed something inside it that should not happen and wrote a warning with a trace of where it was. Such warnings usually come from a driver; the first line of the report names it.",
        impact: "Usually nothing you can see: the system carries on. Sometimes it goes with a flicker, a stutter or a device that stops working. Warnings that keep coming point at a driver that needs an update.",
        harmless_reason: Some("It came once, over an hour ago, and has not come back; one warning like this on its own usually changes nothing you can see."),
        steps: steps_kernel_warning,
    },
    Family {
        id: "firewall_out",
        title: "The firewall held back outgoing traffic",
        // A network name after `OUT=`: the packet was on its way out.
        rules: &[k(r"^[^=]{0,127}(?i:drop|reject|block|den(?:y|ied)|prohibit|refuse|discard)[^=]{0,127}IN=\S* OUT=\S+ (?:PHYSIN=|PHYSOUT=|MAC|SRC=|ARP )")],
        what: "The firewall (the guard that decides which network traffic is let through) stopped something on its way out. It came from this computer, or it was passing through, as with virtual machines and containers.",
        impact: "What wanted to connect could not. If a program, a printer or a virtual machine does not work, this can be the reason. If you set the firewall up this way yourself, all is well.",
        steps: steps_firewall_out,
        ..LOOK
    },
    Family {
        id: "service_section",
        title: "A whole part of a service's file was skipped",
        rules: &[one(&["systemd"], r"^\S+:<n>: Unknown section '.{1,80}'(?:\. Ignoring|, ignoring)")],
        what: "The file that describes a background service has a part with a heading that this version of the system does not know. The system skips that part with every setting in it.",
        impact: "None of the settings in that part has any effect. If one of them limits what the service may do, or says when it starts, that does not happen.",
        steps: steps_service_section,
        ..LOOK
    },
    Family {
        id: "stop_timeout",
        title: "A program had to be forced to close",
        rules: &[one(&["systemd"], r"^\S+: State '(?:stop|final)-[\w-]+' timed out\."), one(&["systemd"], r"^\S+: Stopping timed out\."), one(&["systemd"], r"^Timed out stopping \S")],
        what: "The system asked a program or a service to close, for example because the computer was switching off. It did not close in time, so the system ended it.",
        impact: "Switching off can take a minute and a half longer. Anything that program had not saved can be lost.",
        steps: steps_stop_timeout,
        ..LOOK
    },
    Family {
        id: "mount_failed",
        title: "A drive or a network folder could not be opened",
        rules: &[
            one(&["systemd"], r"^Failed to mount \S"),
            one(&["systemd"], r"^Timed out (?:mounting|waiting for device) \S"),
            one(&["systemd"], r"^\S+\.(?:mount|automount): (?:Mounting timed out|Failed with result ')"),
        ],
        what: "The system was told to open a drive or a network folder (to mount it). That did not work, or the drive never turned up.",
        impact: "The files on it cannot be reached, and starting the computer can take a minute and a half longer. An unplugged drive, or an old line in /etc/fstab (the list of drives to open at start-up), is the usual cause.",
        steps: steps_mount_failed,
        ..LOOK
    },
    Family {
        id: "unmount_failed",
        title: "A drive could not be closed in the usual way",
        rules: &[one(&["systemd"], r"^(?:Failed|Timed out) unmounting \S"), one(&["systemd"], r"^\S+\.mount: (?:Unmounting timed out|Mount process timed out)")],
        what: "A drive or a folder was still in use when the system wanted to close it (to unmount it), most often while the computer was switching off.",
        impact: "Usually nothing is lost: when the computer switches off, the system tries once more at the very end. A program that does not close in time is the usual cause.",
        steps: steps_open_drives,
        ..LOOK
    },
    Family {
        id: "dependency_failed",
        title: "Something did not start because something else failed",
        rules: &[one(&["systemd"], r"^Dependency failed for \S")],
        what: "One part of the system waits for another before it starts. The other one failed or was missing, so this one was not started either.",
        impact: "What it is there to do may not be done. A message shortly before it says what failed first: that is the one to look at.",
        steps: steps_dependency_failed,
        ..LOOK
    },
    Family {
        id: "driver_missing",
        title: "A driver could not be loaded at start-up",
        rules: &[one(&["systemd-modules-load"], r"^Failed to (?:find|insert|look up) module ")],
        what: "There is a list of extra drivers to load when the computer starts. One of them was not found, or it does not fit this computer or this version of the system.",
        impact: "What needs that driver does not work, such as virtual machines or a special device. An old entry for something you removed, or a driver that was not made anew after an update, is the usual cause.",
        steps: steps_driver_missing,
        ..LOOK
    },
    Family {
        id: "firmware_missing",
        title: "A device asked for a file that is not installed",
        rules: &[k(r"^(?:\S+ \S+: )?Direct firmware load for \S+ failed with error -<n>")],
        what: "Some devices need a small program (firmware) from the system when they start. The file one of them asked for is not there.",
        impact: "Often the device takes another file and works. If something does not work, such as Wi-Fi, Bluetooth or the sound, this can be the reason.",
        steps: steps_net_firmware,
        ..LOOK
    },
    Family {
        id: "log_not_closed",
        title: "The log was not closed properly last time",
        rules: &[one(&["systemd-journald"], r"^File \S+ corrupted or uncleanly shut down, renaming and replacing")],
        what: "The system found a file of its own log damaged or not closed, put it aside and started a new one. That happens after a power cut, a freeze, or when the computer is forced off.",
        impact: "Programs that were open then may have lost unsaved work. If nobody forced the computer off and the power stayed on, look at the drive's health on the Drives page.",
        steps: steps_open_drives,
        ..LOOK
    },
    Family {
        id: "partition_list",
        title: "A drive's list of partitions does not fit the drive",
        rules: &[
            // `block/partitions/efi.c`
            k(r"^GPT: ?(?:Primary header |Alternate GPT header |Use GNU Parted |first_usable_lbas |last_usable_lbas |disk_guids |num_partition_entries |sizeof_partition_entry |partition_entry_array_crc)"),
            k(r"^(?:Alternate|Primary) GPT is invalid, using "),
        ],
        what: "A drive keeps the list of its partitions twice, at its start and at its end. The two do not match, or one of them is missing or damaged.",
        impact: "This is normal on a USB stick that a system image was written to, and after a drive was copied to a larger one. On any other drive it can be a sign of damage: back up what matters before you change its partitions.",
        steps: steps_open_drives,
        ..LOOK
    },
    Family {
        id: "policy_denied",
        title: "A security rule stopped a program",
        rules: &[any(r"^SELinux is preventing \S+ from "), one(&["dbus-broker"], r"^A security policy denied \S+ to send ")],
        what: "The system has rules for what a program may do. A program tried something that they do not allow and was refused.",
        impact: "That one thing did not work; usually the program simply runs on. If you do not know the program, find out what it is before you allow it anything.",
        ..LOOK
    },
    Family {
        id: "rights_refused",
        title: "Administrator rights were refused",
        rules: &[one(&["sudo"], r"^\S+ : (?:user NOT in sudoers|user NOT authorized on host|command not allowed) ;")],
        what: "Somebody, or a program, asked for administrator rights from an account that may not have them.",
        impact: "Nothing was changed. If it was not you, find out who else uses this account.",
        ..LOOK
    },
    Family {
        id: "password_refused",
        title: "A password was wrong or missing",
        rules: &[
            one(&["sudo"], r"^\S+ : (?:<n> incorrect password attempts?|a password is required|a terminal is required to \S+) ;"),
            any(r"^pam_unix\([\w-]+:auth\): (?:conversation failed|auth could not identify password for \[)"),
        ],
        what: "Somebody, or a program, asked for something that needs a password, such as administrator rights, and the password was wrong or was not given.",
        impact: "Nothing was changed. A typing mistake, or a program that had no way to ask, is the usual reason. If it was neither you nor a program of yours, change your password.",
        ..LOOK
    },
    Family {
        id: "remote_refused",
        title: "Somebody could not sign in over the network",
        rules: &[
            one(SSH_SOURCES, r"^(?:error: )?maximum authentication attempts exceeded for "),
            one(SSH_SOURCES, r"^(?:error: )?PAM: .{1,80} for .{1,120} from \S+$"),
            one(SSH_SOURCES, r"^(?:fatal: )?Timeout before authentication for "),
            one(SSH_SOURCES, r"^pam_unix\(sshd:auth\): "),
        ],
        what: "The service for remote access (SSH) turned away somebody who tried to sign in to this computer from another one.",
        impact: "These attempts did not get in. If it was not you, it is most often a program that tries passwords on every computer it finds. If you do not use remote access, switch that service off.",
        steps: steps_remote_refused,
        ..LOOK
    },
    Family {
        id: "disk_password",
        title: "The password for a locked drive was not accepted",
        rules: &[one(&["systemd-cryptsetup"], r"^Failed to activate (?:with specified passphrase|using supplied passwords)\."), one(&["systemd-cryptsetup"], r"^Too many attempts to activate; giving up")],
        what: "Somebody typed a password for an encrypted drive that did not fit, for example when the computer started.",
        impact: "If the drive opened afterwards, all is well: it was a typing mistake. If the right password is refused every time, the start of the drive may be damaged: do not format it.",
        ..LOOK
    },
    Family {
        id: "split_lock",
        title: "A program is slowed down on purpose",
        rules: &[k(r"^x<n>/split lock detection: #AC: .{1,60} took a split_lock trap at address: ")],
        what: "A program, often a game, does something that holds up every part of the processor at once (a \"split lock\"). The system slows that program down so that the others can go on.",
        impact: "That program can stutter or run slowly. Nothing is damaged. An update of the program can put it right.",
        ..LOOK
    },
    Family {
        id: "cpu_weakness",
        title: "A known weakness of the processor is not fully closed",
        rules: &[
            // `arch/x86/kernel/cpu/bugs.c`
            k(r"^(?:MDS|TAA|MMIO Stale Data) CPU bug present and SMT on, data leak possible"),
            k(r"^[\w <>:]{0,40}WARNING: .{0,140}data leaks possible"),
            k(r"^VMSCAPE: SMT on, STIBP is required for full protection"),
        ],
        what: "With this processor, one program can guess a little of what another one keeps in memory. The system protects against that, but with the present settings a gap is left.",
        impact: "Somebody can only use it with a program or a web page that already runs on this computer. Install the waiting updates of the system and the browser.",
        steps: steps_updates,
        ..LOOK
    },
    Family {
        id: "old_microcode",
        title: "The processor's own software is out of date",
        rules: &[k(r"^x<n>/CPU: Running old microcode")],
        what: "A processor runs a small program of its own (microcode), and its maker has published a newer version than the one in use.",
        impact: "Errors and weaknesses that are already put right can still affect this computer. On many systems the package is called intel-ucode or amd-ucode.",
        steps: steps_updates,
        ..LOOK
    },
    Family {
        id: "clock_unsteady",
        title: "The processor's clock was not steady",
        rules: &[k(r"^clocksource: (?:timekeeping watchdog on CPU<n>: )?Marking clocksource '?\w+'? (?:as )?unstable ")],
        what: "The system compared the clock inside the processor with another one. They did not agree, so it uses the other one until the next start.",
        impact: "The time stays right. Games and other programs that look at the clock very often can run a little slower. If it comes back at every start, look for a firmware update from the computer's maker.",
        ..LOOK
    },
    Family {
        id: "driver_unknown",
        title: "A driver from outside the system was loaded",
        rules: &[
            // `kernel/module/main.c`
            k(r"^\S+: loading out-of-tree module taints kernel"),
            k(r"^\S+: module license (?:'.{0,60}' )?taints kernel"),
            k(r"^\S+: module verification failed: signature and/or required key missing - tainting kernel"),
            k(r"^\S+: .{1,60}: kernel tainted\.$"),
            k(r"^\S+: module uses symbols .{1,120} from proprietary module \S+, inheriting taint"),
        ],
        what: "The system loaded a driver that did not come with it. The line starts with the driver's name, and Lunaris does not know that name.",
        impact: "If you installed it yourself, for example for a special device, all is well. If you do not know the name, find out what it belongs to: a driver can do everything on this computer.",
        ..LOOK
    },
    Family {
        id: "service_failed",
        title: "A background service failed",
        rules: &[
            one(&["systemd"], r"^\S+: Failed with result '"),
            one(&["systemd"], r"^Failed to start \S"),
            one(&["systemd"], r"^\S+: Main process exited, code="),
            one(&["systemd"], r"^\S+: Start request repeated too quickly"),
            one(&["systemd"], r"^\S+: Scheduled restart job"),
            one(&["systemd"], r"^\S+: (?:[\w-]+ operation timed out|Watchdog timeout \(limit )"),
            one(&["systemd"], r"^Timed out starting \S"),
        ],
        verdict: L,
        floor: L,
        ceiling: A,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[Need::Service],
        what: "A background service (a program that runs without a window) stopped with an error, could not start or took too long. One that fails again and again is started a few times, and then the system stops trying.",
        impact: "What it is there to do, such as syncing, backing up or connecting, may not have been done. Some services start again by themselves.",
        harmless_reason: None,
        steps: steps_service,
    },
    Family {
        id: "snapshot_notice",
        title: "The snapshot tool reported a problem",
        rules: &[one(SNAPSHOT_SOURCES, r"^.{0,100}(?:[Ee]rror|ERROR|[Ff]ailed)")],
        verdict: L,
        floor: L,
        ceiling: L,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "The tool that keeps snapshots (saved copies of the system that you can go back to) reported a problem.",
        impact: "The newest snapshot may be missing, or may not be offered when the computer starts. Then there is no recent copy to go back to.",
        harmless_reason: None,
        steps: steps_snapshots,
    },
    Family {
        id: "net_firmware",
        title: "A network or Bluetooth chip could not load its firmware",
        rules: &[k(r"^Bluetooth: hci<n>: Failed to (?:load|download) firmware"), k(r"^iwlwifi \S+: (?:Failed to load firmware|no suitable firmware found)")],
        verdict: L,
        floor: L,
        ceiling: A,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "A Wi-Fi or Bluetooth chip needs a small built-in program (firmware) from the system, and the system could not give it. The chip usually does not work at all then.",
        impact: "That Wi-Fi or Bluetooth connection stays unavailable, so devices or networks that depend on it cannot be used. A missing firmware file or an unfinished update is the usual cause.",
        harmless_reason: None,
        steps: steps_net_firmware,
    },
    Family {
        id: "net_flap",
        title: "The network or Bluetooth connection dropped",
        rules: &[
            k(r"^.{0,80}\bLink is (?:Down|Up)\b"),
            k(r"^iwlwifi \S+: (?:Microcode SW error|Start IWL Error Log Dump|.{0,40}(?:FW|[Ff]irmware) error)"),
            k(r"^Bluetooth: hci<n>: (?:command <hex> tx timeout|Opcode <hex> failed)"),
        ],
        verdict: H,
        floor: H,
        ceiling: L,
        data_loss: false,
        raise_when_repeated: true,
        startup_only: false,
        needs: &[],
        what: "A network cable or card, or the Wi-Fi or Bluetooth chip, lost its connection or reported a firmware (built-in software) error.",
        impact: "Now and then this is normal. Over and over it means a loose cable, a flaky driver or a failing card, and downloads, calls and file copies will break off.",
        harmless_reason: Some("Connections go down and up in normal use, for example when a cable is moved or the computer wakes from sleep."),
        steps: steps_net,
    },
    Family {
        id: "boot_firmware",
        title: "The firmware reported an oddity at start-up",
        rules: &[
            k(r"^ACPI Error: "),
            k(r"^ACPI Warning: "),
            k(r"^ACPI BIOS Error "),
            k(r"^ACPI BIOS Warning "),
            k(r"^.{0,80}\[Firmware Bug\]: "),
            k(r"^.{0,80}\[Firmware Warn\]: "),
        ],
        verdict: H,
        floor: H,
        ceiling: L,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: true,
        needs: &[],
        what: "The firmware (the built-in software that starts the computer) told the system about something odd while it started.",
        impact: "On many computers this is normal and changes nothing. At worst a feature such as sleep or fan control misbehaves, and only a firmware update from the maker can fix it.",
        harmless_reason: Some("Many computers print these at every start; they come from the maker's firmware and change nothing you can see."),
        steps: steps_firmware,
    },
    Family {
        id: "firewall_block",
        title: "The firewall blocked connection attempts",
        // Every firewall writes such a line through the kernel, with a first word of its own choice.
        rules: &[k(r"^[^=]{0,127}(?i:drop|reject|block|den(?:y|ied)|prohibit|refuse|discard)[^=]{0,127}IN=\S* OUT=\S* (?:PHYSIN=|PHYSOUT=|MAC|SRC=|ARP )")],
        verdict: H,
        floor: H,
        ceiling: H,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "The firewall (the guard that decides which network traffic may come in) turned these away. They usually come from other devices that look around on the network.",
        impact: "Only if a program or a device of yours cannot connect could the firewall be the reason.",
        harmless_reason: Some("That is its job."),
        steps: steps_none,
    },
    Family {
        id: "sched_attrs",
        title: "A program asked for a higher priority and was refused",
        rules: &[
            any(r"^Failed to apply scheduling attributes to thread <n>: Operation not permitted$"),
            one(&["rtkit-daemon"], r"^Warning: Reached (?:burst|maximum concurrent (?:user|process|threads)) limit.{0,80}, denying request"),
        ],
        verdict: H,
        floor: H,
        ceiling: H,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "A program asked the system to run one of its parts with a higher priority, and the system said no.",
        impact: "The program runs normally, just without the boost. Nothing is lost and nothing gets worse.",
        harmless_reason: Some("A priority request was refused; the program carries on at normal priority."),
        steps: steps_none,
    },
    Family {
        id: "firewall_noted",
        title: "The firewall took note of some traffic",
        rules: &[k(r"^\[UFW AUDIT(?: INVALID)?\] IN=")],
        what: "The firewall is set to write down more than what it blocks.",
        impact: "These lines do not say that anything was blocked.",
        harmless_reason: Some("The firewall is set to keep such notes."),
        ..NOTE
    },
    Family {
        id: "snapshot_menu",
        title: "The start-up menu leaves out older snapshots",
        rules: &[one(&["limine-snapper-sync"], r"^Snapshot limit mismatch: <n> Snapper snapshots exceed configured MAX_SNAPSHOT_ENTRIES="), one(&["limine-snapper-sync"], r"^Snapshot limit reached: Auto pruning older snapshot entries")],
        what: "There are more snapshots (saved copies of the system that you can go back to) than the start-up menu is set to show, so it lists only the newest ones.",
        impact: "To see more of them when the computer starts, raise MAX_SNAPSHOT_ENTRIES in the settings of limine-snapper-sync.",
        harmless_reason: Some("Only the list in the menu is kept short; no snapshot is deleted for it."),
        steps: steps_snapshots,
        ..NOTE
    },
    Family {
        id: "bus_lock",
        title: "A program held up the processor for a moment",
        rules: &[k(r"^x<n>/split lock detection: #DB: .{1,60} took a bus_lock trap at address: "), k(r"^handle_bus_lock: <n> callbacks suppressed")],
        what: "A program, often a game, did something that briefly holds up every part of the processor (a \"bus lock\").",
        impact: "Very many of them can make the computer a little slower.",
        harmless_reason: Some("The system only takes note of it, and the program runs on."),
        ..NOTE
    },
    Family {
        id: "driver_outside",
        title: "A driver from outside the kernel is in use",
        rules: &[
            k(concat!(r"^(?:", known_drivers!(), r"): (?:loading out-of-tree module taints kernel|module license (?:'.{0,60}' )?taints kernel|module verification failed: signature and/or required key missing - tainting kernel)")),
            k(concat!(r"^(?:", known_drivers!(), r"): module uses symbols .{1,120} from proprietary module nvidia\w*, inheriting taint")),
            k(r"^NVRM: loading NVIDIA UNIX (?:Open |x<n>_<n> |aarch<n> )?Kernel Module "),
        ],
        what: "The kernel (the core of the system) takes note when it loads a driver that is not part of it, such as NVIDIA's graphics driver or the one of a program for virtual machines. It calls this \"tainted\".",
        impact: "Nothing changes for you.",
        harmless_reason: Some("It is a mark for the kernel's makers, for when somebody sends them a report. It is not a fault."),
        ..NOTE
    },
    Family {
        id: "cpu_feature_off",
        title: "An extra feature of the processor is not there or switched off",
        rules: &[
            k(r"^virt/tdx: TDX not supported by the host platform"),
            k(r"^(?:x<n>/cpu: )?SGX (?:disabled or unsupported by BIOS|virtualization disabled due to lack of VMX)"),
            k(r"^x<n>/cpu: VMX \((?:outside|inside) TXT\) disabled by BIOS"),
            k(r"^kvm\w*: (?:VMX|SVM) not supported by CPU <n>"),
        ],
        what: "At start-up the system looks for extra features of the processor, such as the ones for virtual machines. One of them is missing, or is switched off in the computer's own set-up menu (the BIOS).",
        impact: "Only virtual machines may need it. If they are slow or do not start, look for virtualization in that menu.",
        harmless_reason: Some("Everyday programs do not use it."),
        ..NOTE
    },
    Family {
        id: "drive_habits",
        title: "The system adapts to a drive",
        rules: &[
            k(r"^ata<n>\.<n>: (?:supports DRM functions and may not be fully accessible|LPM support broken, forcing max_power|Model '.{1,60}', rev '.{0,20}', applying quirks: )"),
            k(r"^nvme nvme<n>: (?:missing or invalid SUBNQN field|Ignoring bogus Namespace Identifiers)"),
            k(r"^sd \S+ \[sd[a-z]+\] (?:No Caching mode page found|Assuming drive cache: write)"),
        ],
        what: "The system knows that this model of drive does some things in its own way, or the drive did not answer a question about itself.",
        impact: "At most the drive uses a little more power or is a little slower.",
        harmless_reason: Some("It is about the model of the drive, not about its health."),
        ..NOTE
    },
    Family {
        id: "sound_habits",
        title: "The system adapts to a USB sound device",
        rules: &[
            k(r"^usb \S+: <n>:<n>: cannot get freq at ep <hex>"),
            k(r"^usb \S+: \[<n>\] FU \[.{1,60}\] ch = <n>, val = "),
            k(r"^usb \S+: Warning! Unlikely (?:big volume step count|small volume range)"),
            k(r"^usb \S+: current rate <n> is different from the runtime rate <n>"),
        ],
        what: "The system asks every sound device about its speed and its volume. This one did not answer, or gave an odd answer.",
        impact: "At most one volume control moves in uneven steps.",
        harmless_reason: Some("The system uses the sound device without that answer."),
        ..NOTE
    },
    Family {
        id: "usb_note",
        title: "A note about the computer's USB sockets",
        rules: &[k(r"^usb: port power management may be unreliable"), k(r"^hub \S+: config failed, hub doesn't have any ports! \(err -<n>\)")],
        what: "While the computer started, the system noted that it cannot switch off every USB socket by itself, or that one USB controller has no sockets.",
        impact: "USB devices work as usual.",
        harmless_reason: Some("Many computers print this at every start."),
        ..NOTE
    },
    Family {
        id: "wifi_file_search",
        title: "The Wi-Fi chip looked for its newest file first",
        rules: &[k(r"^iwlwifi \S+: Direct firmware load for iwlwifi-\S+ failed with error -<n>")],
        what: "Intel's Wi-Fi asks for the newest version of its firmware (its built-in software) first, and then for older ones until it finds one that is installed.",
        impact: "If it finds none at all, the log says that in a message of its own.",
        harmless_reason: Some("It goes on to the next version that is installed."),
        ..NOTE
    },
    Family {
        id: "wifi_country",
        title: "No country is set for Wi-Fi",
        rules: &[one(UDEV_SOURCES, r"^cfg<n>: Process '/usr/bin/set-wireless-regdom' failed with exit code <n>\.")],
        what: "Every country allows other Wi-Fi channels. Most often this line means that no country is chosen in /etc/conf.d/wireless-regdom, so the rules that are allowed everywhere are used.",
        impact: "A few channels and the highest speeds may be left out.",
        harmless_reason: Some("Wi-Fi works with the rules that are allowed everywhere."),
        ..NOTE
    },
    Family {
        id: "bluetooth_note",
        title: "A Bluetooth chip said something unexpected",
        rules: &[k(r"^Bluetooth: hci<n>: (?:(?:ACL|SCO|ISO) packet for unknown connection handle <n>|unexpected event for opcode <hex>)")],
        ceiling: L,
        raise_when_repeated: true,
        what: "The Bluetooth chip sent something the system did not expect, often while a device was connecting or leaving.",
        impact: "If headphones, a mouse or a keyboard keep dropping out, move them closer or connect them anew.",
        harmless_reason: Some("The system leaves it out and carries on."),
        ..NOTE
    },
    Family {
        id: "driver_slow",
        title: "A driver took a little long",
        rules: &[k(r"^workqueue: .{1,80} hogged CPU for ><n>us <n> times, consider switching to WQ_UNBOUND")],
        what: "A driver did a piece of its work that took longer in one go than the system likes.",
        impact: "At most a very short stutter.",
        harmless_reason: Some("It is a hint for the people who make the driver."),
        ..NOTE
    },
    Family {
        id: "repeats_left_out",
        title: "Repeated lines were left out of the log",
        rules: &[k(r"^(?:net_ratelimit|kauditd_printk_skb): <n> callbacks suppressed")],
        what: "Many lines of the same kind came at once, so the system wrote only the first of them.",
        impact: "The lines around it say what was going on.",
        harmless_reason: Some("It only says that repeats were left out."),
        ..NOTE
    },
    Family {
        id: "device_rule",
        title: "A rule for a device names a group that is not there",
        rules: &[one(UDEV_SOURCES, r"^\S+:<n> Failed to resolve (?:group|user) .{1,60}, ignoring: ")],
        what: "A rule says which people may use a certain device, and it names a group that does not exist on this computer.",
        impact: "Only if a program cannot reach the device the rule is for could this be the reason.",
        harmless_reason: Some("The system leaves out that part of the rule and carries on."),
        ..NOTE
    },
    Family {
        id: "folder_rights",
        title: "A folder has other permissions than its service planned",
        rules: &[any(r"^bluetooth\.service: ConfigurationDirectory 'bluetooth' already exists but the mode is different")],
        what: "Who may open the folder of the Bluetooth service is set a little differently from what the service's makers wrote down.",
        impact: "Bluetooth works as usual.",
        harmless_reason: Some("The system leaves the folder as it is, and the service uses it."),
        ..NOTE
    },
    Family {
        id: "service_file_note",
        title: "A line in a service's file was skipped",
        rules: &[one(&["systemd"], r"^\S+:<n>: Unknown key .{1,120}, ignoring")],
        what: "The file that describes a background service has a line that this version of the system does not know.",
        impact: "That one line has no effect. If you wrote it yourself, check its spelling.",
        harmless_reason: Some("Only that one line is skipped; the rest of the file is used."),
        ..NOTE
    },
    Family {
        id: "switching_off",
        title: "A start was skipped because the computer was switching off",
        rules: &[one(&["systemd"], r"^\S+: Failed to enqueue SYSTEMD_(?:USER_)?WANTS job, ignoring: Transaction for \S+ is destructive \((?:systemd-)?(?:poweroff|reboot|halt|shutdown|exit|kexec|soft-reboot)\.(?:target|service) has 'start' job queued")],
        what: "While the computer was switching off or you were logging out, a device was noticed once more. What usually starts together with it was not started any more.",
        impact: "It starts as usual next time.",
        harmless_reason: Some("Nothing had to be started at that moment."),
        ..NOTE
    },
    Family {
        id: "request_unanswered",
        title: "A program asked for something that is not there",
        rules: &[
            one(&["dbus-broker-launch"], r"^Service file '.{1,200}' is not named after the D-Bus name '"),
            one(&["dbus-broker-launch"], r"^Ignoring duplicate name '.{1,120}' in service file '"),
            one(&["dbus-broker-launch"], r"^Activation request for '.{1,120}' failed: The systemd unit '.{1,120}' could not be found"),
            // `avahi-daemon/dbus-protocol.c`: a request it does not know.
            one(&["avahi-daemon"], r"^Missed message \S+::\S+\(\)$"),
            one(&["wireplumber", "pipewire", "pipewire-pulse"], r"^.{0,40}Failed to get percentage from UPower: org\.freedesktop\.DBus\.Error\.(?:NameHasNoOwner|ServiceUnknown)"),
        ],
        what: "Programs can ask each other for help. One asked for a helper that is not installed or not running, or for something the helper does not know. Or a helper is listed twice or under another name.",
        impact: "Only if something is missing, such as notifications or a battery level, could this be the reason.",
        harmless_reason: Some("The program that asked goes on without it."),
        ..NOTE
    },
    Family {
        id: "network_names",
        title: "Two programs look for devices on the network",
        rules: &[one(&["avahi-daemon"], r"^\*\*\* WARNING: Detected another IPv<n> mDNS stack running on this host"), one(&["systemd-resolved"], r"^mDNS-IPv<n>: There appears to be another mDNS responder running")],
        what: "Printers, speakers and other computers on the network are found by a program that should run only once. Here two of them do that.",
        impact: "If a printer or a speaker is not always found, this can be the reason.",
        harmless_reason: Some("It only matters for finding devices on your own network."),
        ..NOTE
    },
    Family {
        id: "name_taken",
        title: "This computer's name was already taken on the network",
        rules: &[one(&["avahi-daemon"], r"^Host name conflict, retrying with \S")],
        what: "Devices find each other by name. This computer's name was in use, by another device or through a second connection of this computer, so a number was added to it.",
        impact: "Other devices see this computer under the name with the number.",
        harmless_reason: Some("Only the name that other devices see changed."),
        ..NOTE
    },
    Family {
        id: "battery_plan",
        title: "The plan for an empty battery was changed",
        rules: &[one(&["upowerd"], r"^Critical action \w+ is unavailable, falling back")],
        what: "The system has a plan for when the battery is nearly empty. The first choice is not possible on this computer, so it takes the next one, such as switching off.",
        impact: "On a computer without a battery it changes nothing.",
        harmless_reason: Some("The next choice is used instead."),
        ..NOTE
    },
    Family {
        id: "sound_gone",
        title: "A sound device went away",
        rules: &[one(SOUND_SOURCES, r"^spa\.alsa: .{0,100}: No such device$"), one(SOUND_SOURCES, r"^spa\.alsa: .{0,60}poll fd error/hangup \(card removed")],
        what: "A sound device was unplugged or switched off while it was in use. A screen with speakers counts too.",
        impact: "The sound moves to another device. If it keeps dropping out, try another cable or socket.",
        harmless_reason: Some("That is how it looks when a sound device is unplugged or switched off."),
        ..NOTE
    },
    Family {
        id: "sound_late",
        title: "A program was late with its sound",
        rules: &[one(SOUND_SOURCES, r"^mod\.protocol-pulse: \S+: \[.{1,80}\] underrun read:<n> avail:")],
        what: "A program did not hand over its sound in time, so for a moment there was nothing to play.",
        impact: "You may hear a short gap or a crackle.",
        harmless_reason: Some("It is a short gap in the sound of one program."),
        ..NOTE
    },
    Family {
        id: "keyring_late",
        title: "The password store was not running yet",
        rules: &[any(r"^gkr-pam: unable to locate daemon control file")],
        what: "When you logged in, the program that keeps your passwords (GNOME Keyring) was not running yet.",
        impact: "If a program asks for the keyring's password after every login, this can be the reason.",
        harmless_reason: Some("It is usually started right after that."),
        ..NOTE
    },
    Family {
        id: "login_screen",
        title: "The login screen wrote down what it did",
        rules: &[
            // Xorg marks its lines: (II) a note, (**) and (==) a setting, (--) something it found. The helper passes them on
            // in quotes, several at a time, and sometimes cut in two. Every line in it has to start with such a mark.
            one(LOGIN_SOURCES, concat!(r#"^"?(?:\\n)?"#, xorg_note!(), r"(?:\\n(?:", xorg_note!(), r#")?)*"?$"#)),
            one(LOGIN_SOURCES, concat!(r#"^" ?UnloadModule: \\"\w+\\"(?:\\n(?:"#, xorg_note!(), r#")?)+"$"#)),
            one(LOGIN_SOURCES, concat!(r#"^" \\"[^"\\]{1,300}\\"(?:\\n(?:"#, xorg_note!(), r#")?)+"$"#)),
            one(LOGIN_SOURCES, r#"^" Server terminated successfully \(<n>\)\. Closing log file\."#),
        ],
        what: "The login screen noted which keyboard, mouse and screens it found, and that it closed them again.",
        impact: "They only look like warnings because of the way they are passed on.",
        harmless_reason: Some("These lines are notes. Lines with a warning or an error in them are listed on their own."),
        ..NOTE
    },
    Family {
        id: "login_second_way",
        title: "The login screen started in its second way",
        rules: &[
            one(&["sddm"], r"^Failed to launch the display server, falling back to DisplayServer="),
            one(LOGIN_SOURCES, r#"^Failed to start "xsetroot -cursor_name left_ptr": "#),
        ],
        what: "The login screen can start in more than one way, and a program for the first one is missing. It took the next way.",
        impact: "At most the mouse pointer on the login screen looks different.",
        harmless_reason: Some("If you can log in, nothing is wrong."),
        ..NOTE
    },
    Family {
        id: "login_number",
        title: "A login got another number",
        rules: &[one(&["systemd-logind"], r"^Existing logind session ID \S+ used by new audit session, ignoring")],
        what: "The system gives every login a number. The one meant for this login was already in use.",
        impact: "Nothing changes for you.",
        harmless_reason: Some("The login simply gets another number."),
        ..NOTE
    },
    Family {
        id: "empty_line",
        title: "Empty lines",
        rules: &[any(r"^$")],
        what: "A program wrote a line without any words.",
        impact: "Nothing can be read from it.",
        harmless_reason: Some("There is nothing in them."),
        ..NOTE
    },
    Family {
        id: "old_way",
        title: "A program does something in an old way",
        rules: &[
            k(r"^warning: .{1,20}' uses wireless extensions which will stop working for Wi-Fi <n> hardware"),
            any(r"^.{0,300}Injection of parameters into signal handlers is deprecated"),
            any(r"^.{0,300}Assigning an object to a signal handler is deprecated"),
            one(&["systemd"], r"^\S+:<n>: .{0,300}(?:is obsolete, automatically updating to|is obsolete, replacing by|references a path below legacy directory /var/run/)"),
            one(&["systemd"], r"^\S+:<n>: .{0,300}Support for KillMode=none is deprecated"),
        ],
        what: "A program uses a way of working that will be retired some day.",
        impact: "After a later update, a part of that program may stop working until the program is updated too.",
        harmless_reason: Some("It works today. The note is for the people who make the program."),
        ..NOTE
    },
    Family {
        id: "inhibit_unsupported",
        title: "A program asked for more than the desktop allows",
        rules: &[one(&["xdg-desktop-portal"], r"^A backend call failed: Inhibiting other than idle not supported")],
        verdict: H,
        floor: H,
        ceiling: H,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "A program asked the desktop to stop something besides the screen going to sleep, and this desktop only supports blocking screen sleep.",
        impact: "The extra request is turned down and the program carries on. Nothing is lost.",
        harmless_reason: Some("The desktop only supports blocking screen sleep, so the extra request is ignored."),
        steps: steps_none,
    },
    Family {
        id: "deprecated_setting",
        title: "A setting uses an old name",
        rules: &[any(r"^DEPRECATED: .+ (?:is|are) deprecated")],
        verdict: H,
        floor: H,
        ceiling: H,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "A program is reading a setting by an old name that its makers plan to retire.",
        impact: "The old name still works today. A future update may stop accepting it, and then that one setting would need renaming.",
        harmless_reason: Some("The old name still works; it is a note to the person who maintains the setting."),
        steps: steps_none,
    },
];

const SNAPSHOT_SOURCES: &[&str] = &["snapper", "snapperd", "limine-snapper-sync", "snap-pac"];
const SSH_SOURCES: &[&str] = &["sshd", "sshd-session", "sshd-auth"];
const UDEV_SOURCES: &[&str] = &["systemd-udevd", "(udev-worker)"];
const SOUND_SOURCES: &[&str] = &["pipewire", "pipewire-pulse", "wireplumber"];
const LOGIN_SOURCES: &[&str] = &["sddm-helper-start-x11user", "sddm-helper", "gdm-x-session"];

// ---- matching ----

fn source_ok(rule: &Rule, source: &str) -> bool {
    match rule.source {
        Source::Kernel => source == "kernel",
        Source::Any => true,
        Source::OneOf(names) => {
            let last = source.rsplit('/').next().unwrap_or(source);
            names.contains(&last)
        }
    }
}

fn compiled() -> &'static Vec<Vec<OnceLock<Regex>>> {
    static C: OnceLock<Vec<Vec<OnceLock<Regex>>>> = OnceLock::new();
    C.get_or_init(|| FAMILIES.iter().map(|f| f.rules.iter().map(|_| OnceLock::new()).collect()).collect())
}

/// Each pattern is built when the first message from its source turns up: building all of them takes a tenth of a second.
fn fits(rule: &Rule, re: &OnceLock<Regex>, norm: &str) -> bool {
    re.get_or_init(|| Regex::new(rule.pattern).expect("fixed catalogue pattern")).is_match(norm)
}

/// Lines with "No space left on device" that are about a limit of the system (locks, shared memory, namespaces, the
/// graphics driver, network tables) and not about room on a drive. What they are is not known well enough to say.
const NOT_A_DRIVE: &str = r"^(?:[^/]*[\s(:])?(?:sem(?:get|op|_open|aphores?)|shm\w+|shared memory|msg(?:get|snd)|epoll\w*|io_uring\w*|perf_event_open|openpty|forkpty|unshare|namespac(?:es?|ing)|libbpf|BPF|RTNETLINK|VIDIOC_\w+|snd_pcm\w*|[Cc]reate (?:cgroup|control group|/\S+ control group)|[Ii]nsert module|(?:modprobe|insmod): (?:ERROR: )?could not insert|intel_do_flush_locked|batchbuffer|DRM_IOCTL\w*|(?:GPU|video|graphics) memory|[Aa]tomic (?:commit|test|modeset))\b|^(?:[^/]*[^/\w.~-])?/sys/";

/// Lines a family must not take even though a rule matches: (family id, regex on the normalised message).
/// Numbers are placeholders by then, so a zero count cannot be told from a real one; such lines are left out.
const NOT: &[(&str, &str)] = &[
    // Btrfs out of room is `disk_full`; clearing free space (discard) that did not work has lost nothing. What a drive
    // turns down is only its failure when it was asked to read, or to write data; the rest is `drive_refused`.
    ("fs_error", r"errno=-<n> (?:No space left|Quota exceeded)|aborted \(-ENOSPC\)|discard failed "),
    ("disk_io", r"critical target error, dev \S+ sector <n> op <hex>:\((?:(?:FLUSH|DISCARD|WRITE_ZEROES|SECURE_ERASE|WRITE_SAME)\)|WRITE\) flags <hex> phys_seg 0 )"),
    ("disk_full", NOT_A_DRIVE),
    // The kernel keeps keys in a store of its own, with a limit of its own.
    ("quota_full", r"(?:^|[\s(:])(?:add_key|request_key|keyctl\w*)\b|\b(?i:create|join|add|link)(?: (?:an?|the|new))*(?: (?:child|session|user|process|thread) key(?: ?ring)?| key ?ring)\b"),
    ("service_failed", r"status=<n>/SUCCESS"),
    ("snapshot_notice", r"\b[Nn]o errors?\b"),
    // What a firewall let through, or only wrote down, it did not block.
    ("firewall_block", r"(?i)^[^=]*(?:allow|accept|audit)"),
    ("firewall_out", r"(?i)^[^=]*(?:allow|accept|audit)"),
    ("firewall_failed", r"status=<n>/SUCCESS"),
    // Remote sign-ins have a family of their own; a driver's memory that ran out is no missing driver.
    ("password_refused", r"^pam_unix\(sshd"),
    ("driver_missing", r"[Nn]o space left on device"),
    // Told apart below, among the harmless ones.
    ("driver_unknown", concat!(r"^(?:", known_drivers!(), r"): ")),
    ("firmware_missing", r"^iwlwifi \S+: Direct firmware load for iwlwifi-"),
    // One line with a warning, an error or an unknown mark among the notes, and it is no plain note any more.
    ("login_screen", r"\((?:EE|WW|NI|\?\?)\)|(?i:fatal|error|fail|cannot|can't|unable|no screens|crash|abort|segfault|segmentation|caught signal|denied|invalid|missing|timed out)"),
];

fn excluded() -> &'static Vec<(&'static str, Regex)> {
    static C: OnceLock<Vec<(&'static str, Regex)>> = OnceLock::new();
    C.get_or_init(|| NOT.iter().map(|(id, p)| (*id, Regex::new(p).expect("fixed catalogue pattern"))).collect())
}

/// Families that say what "No space left on device" was about when it was not simply a full drive.
const NOT_JUST_FULL: &[&str] = &["boot_full", "temp_full", "usb_bandwidth", "watch_limit"];

/// The first family (in severity order) with a rule that matches this source and normalised message. A more exact
/// family for the same words comes before `disk_full`.
pub fn family_of(source: &str, norm: &str) -> Option<&'static Family> {
    // These two only load drivers: what had no room was the memory for one.
    let loader = source_ok(&one(&["modprobe", "insmod"], ""), source);
    let hit = |f: &Family, regexes: &[OnceLock<Regex>]| f.rules.iter().zip(regexes.iter()).any(|(rule, re)| source_ok(rule, source) && fits(rule, re, norm)) && !excluded().iter().any(|(id, re)| *id == f.id && re.is_match(norm)) && !(loader && f.id == "disk_full");
    // Of a line that was too long to keep, the end is not known: it can say anything.
    let cut = norm.ends_with("… (cut off)");
    let mut hits = FAMILIES.iter().zip(compiled()).filter(|(f, regexes)| !(cut && f.verdict == H) && hit(f, regexes)).map(|(f, _)| f);
    let first = hits.next()?;
    if first.id == "disk_full" { hits.find(|f| NOT_JUST_FULL.contains(&f.id)).or(Some(first)) } else { Some(first) }
}

// ---- steps ----

/// A name from the readings that is shown to the owner: no control characters, at most 60 characters.
fn shown(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(60).collect()
}

fn steps_none(_: &FindingFacts) -> Vec<Step> {
    Vec::new()
}

fn steps_fs_error(f: &FindingFacts) -> Vec<Step> {
    let mut steps = vec![by_hand("Back up what matters now: copy your important files to another drive, before doing anything else.")];
    if !f.damaged.is_empty() {
        steps.push(by_hand("A damaged file that belongs to a program can be replaced: reinstall that program. A file of your own needs a good copy from a backup."));
    }
    steps.push(page(Page::Drives, None, "Open Drives to see the drive's health"));
    steps
}

fn steps_disk_io(f: &FindingFacts) -> Vec<Step> {
    let mut steps = vec![by_hand("Back up what matters now: copy your important files to another drive.")];
    if let Some(bad) = f.drives.iter().find(|d| d.health_ok == Some(false)) {
        let word = bad.health_word.as_deref().map(shown).unwrap_or_else(|| "not healthy".into());
        steps.push(by_hand(&format!("Lunaris reads the drive {} as: {}. Treat it as failing.", shown(&bad.device), word)));
    }
    if f.drives.is_empty() {
        steps.push(by_hand("Lunaris could not find which drive this was, so it cannot say how healthy it is. Open Drives and check each one."));
    }
    steps.push(page(Page::Drives, None, "Open Drives to see the drive's health"));
    steps
}

fn steps_open_drives(_: &FindingFacts) -> Vec<Step> {
    vec![page(Page::Drives, None, "Open Drives to see the drive's health")]
}

fn steps_drive_refused(f: &FindingFacts) -> Vec<Step> {
    let mut steps = vec![page(Page::Storage, None, "Unmount it in Storage before you unplug it")];
    steps.extend(steps_open_drives(f));
    steps
}

fn steps_not_safely_removed(_: &FindingFacts) -> Vec<Step> {
    vec![
        by_hand("Open the drive and look at the files you saved to it last: do they open?"),
        by_hand("To clear the mark, have the drive checked. For a drive used with Windows: in Windows, right-click it, then Properties, Tools, Check."),
        page(Page::Storage, None, "Next time, unmount it in Storage before you unplug it"),
    ]
}

fn steps_disk_full(_: &FindingFacts) -> Vec<Step> {
    vec![page(Page::Storage, None, "See what takes the room in Storage"), act(Action::OpenCleaner, "Open Clean up (it already ticks what is safe)")]
}

fn steps_quota_full(_: &FindingFacts) -> Vec<Step> {
    vec![by_hand("Delete what you do not need in that place, and empty the trash: what is in the trash counts too."), page(Page::Storage, None, "See what takes the room in Storage")]
}

fn steps_boot_full(_: &FindingFacts) -> Vec<Step> {
    vec![
        copy("df -h /boot /efi", "See how full that place is in a terminal"),
        by_hand("Remove a kernel you no longer use, or old snapshots that are offered at start-up. Then run the update again, before you restart the computer."),
    ]
}

fn steps_temp_full(_: &FindingFacts) -> Vec<Step> {
    vec![copy("df -h /tmp /dev/shm /run/user/*", "See how full these folders are in a terminal"), by_hand("Close programs that work with large files and try again. When these folders are kept in memory, a restart empties them.")]
}

fn steps_usb_bandwidth(_: &FindingFacts) -> Vec<Step> {
    vec![by_hand("Plug the camera or the sound device into another USB socket, directly on the computer and not on a hub."), by_hand("If that does not help, choose a smaller picture size, or unplug another camera or sound device.")]
}

fn steps_watch_limit(_: &FindingFacts) -> Vec<Step> {
    vec![
        by_hand("Close programs that watch many files, such as code editors, sync programs and file indexers. Then start the program that wrote this again."),
        copy("cat /proc/sys/fs/inotify/max_user_watches", "See the limit in a terminal"),
    ]
}

fn steps_hw_error(_: &FindingFacts) -> Vec<Step> {
    vec![
        by_hand("If this comes back, back up what matters and have the memory and the connections checked."),
        copy("journalctl -k -b --no-pager -g 'AER|EDAC|mce|Hardware Error|Memory failure'", "Read this start-up's hardware error lines in a terminal"),
    ]
}

fn steps_thermal(_: &FindingFacts) -> Vec<Step> {
    vec![
        page(Page::History, Some("metric=cpu_temp"), "See when it was hot in History"),
        by_hand("Check that the vents are clear and the fans turn; dust is the usual cause."),
    ]
}

fn steps_gpu(f: &FindingFacts) -> Vec<Step> {
    let mut steps = Vec::new();
    match f.gpu_driver.as_deref() {
        Some("nvidia") => {
            steps.push(by_hand("The log line names NVIDIA's driver. The command below shows which version is installed."));
            steps.push(copy("nvidia-smi --query-gpu=driver_version --format=csv,noheader", "Show NVIDIA's driver version"));
        }
        Some(d) => {
            steps.push(by_hand(&format!("The log line names the {} driver, which comes with the kernel (the core of the system). The command below shows the kernel version.", shown(d))));
            steps.push(copy("uname -r", "Show the kernel version"));
        }
        None => {
            steps.push(by_hand("The log line names the driver: amdgpu, i915 and nouveau come with the kernel; NVRM is NVIDIA's driver. Use the matching command below."));
            steps.push(copy("uname -r", "Show the kernel version (it carries amdgpu, i915 and nouveau)"));
            steps.push(copy("nvidia-smi --query-gpu=driver_version --format=csv,noheader", "Show NVIDIA's driver version (for NVRM lines)"));
        }
    }
    steps.push(page(Page::History, Some("metric=gpu_temp"), "See whether the graphics card ran hot in History"));
    steps
}

fn steps_gpu_lost(_: &FindingFacts) -> Vec<Step> {
    vec![
        by_hand("Save what you can and switch the computer off completely, not only restart it."),
        by_hand("If it happens again, switch it off, pull the plug, and check that the graphics card and its power cable sit firmly."),
        page(Page::History, Some("metric=gpu_temp"), "See whether the graphics card ran hot in History"),
    ]
}

fn steps_display_late(_: &FindingFacts) -> Vec<Step> {
    vec![by_hand("If it keeps happening, try another cable to the screen and a lower refresh rate."), page(Page::Apps, None, "See which packages are waiting in Apps")]
}

fn steps_sleep_failed(_: &FindingFacts) -> Vec<Step> {
    vec![
        by_hand("If it keeps happening, unplug USB devices and close programs one after the other, and see which one keeps the computer awake."),
        copy("journalctl -b -k --no-pager -g 'Freezing|refusing to freeze|failed to suspend'", "Read the lines about sleep in a terminal"),
    ]
}

fn steps_drive_wake_failed(_: &FindingFacts) -> Vec<Step> {
    vec![by_hand("Save your open work to another drive, then restart the computer."), page(Page::Drives, None, "Open Drives to see the drive's health")]
}

fn steps_firewall_out(_: &FindingFacts) -> Vec<Step> {
    vec![by_hand("If something of yours does not work: \"Show in the log\" opens the lines. DST= is where it wanted to go and DPT= the number (the port) to allow in the firewall's settings.")]
}

fn steps_service_section(_: &FindingFacts) -> Vec<Step> {
    vec![by_hand("The line names the file and the heading. If you wrote the file yourself, check the spelling; the usual headings are [Unit], [Service], [Timer] and [Install]. If it came with a program, update that program.")]
}

fn steps_wake_failed(_: &FindingFacts) -> Vec<Step> {
    vec![by_hand("Unplug the device and plug it in again, or restart the computer."), page(Page::Apps, None, "See which packages are waiting in Apps")]
}

fn steps_stop_timeout(_: &FindingFacts) -> Vec<Step> {
    vec![
        by_hand("The line names what was closed. If it is \"user@\" or \"session\", it was one of the programs you had open: close them yourself before you switch the computer off, and see whether it still takes so long."),
        copy("journalctl --no-pager -t systemd -g 'timed out'", "See how often this happened, and to what, in a terminal"),
    ]
}

fn steps_mount_failed(_: &FindingFacts) -> Vec<Step> {
    vec![by_hand("Plug the drive in, or connect to the network it is on, and restart the computer."), copy("cat /etc/fstab", "See the list of drives to open at start-up in a terminal"), page(Page::Drives, None, "Open Drives to see which drives are there")]
}

fn steps_dependency_failed(_: &FindingFacts) -> Vec<Step> {
    vec![by_hand("\"Show in the log\" opens the lines around it. Look for a line just before it that says \"Failed\"."), page(Page::Startup, None, "Open Startup")]
}

fn steps_driver_missing(_: &FindingFacts) -> Vec<Step> {
    vec![
        by_hand("If you installed updates and have not restarted since, restart the computer first."),
        copy("systemctl status systemd-modules-load.service --no-pager", "See which driver it was in a terminal"),
        page(Page::Apps, None, "See which packages are waiting in Apps"),
    ]
}

fn steps_remote_refused(_: &FindingFacts) -> Vec<Step> {
    vec![by_hand("The service is called sshd (on some systems ssh)."), copy("systemctl status sshd --no-pager", "See whether it is running in a terminal")]
}

fn steps_updates(_: &FindingFacts) -> Vec<Step> {
    vec![by_hand("Install the waiting updates and restart the computer."), page(Page::Apps, None, "See which packages are waiting in Apps")]
}

fn steps_oom(_: &FindingFacts) -> Vec<Step> {
    vec![page(Page::Overview, None, "Open the Overview and its memory details")]
}

fn usb_port_steps(u: &UsbFacts) -> Vec<Step> {
    let mut steps = Vec::new();
    for p in u.ports.iter().take(4) {
        let port = shown(&p.name);
        steps.push(by_hand(&match &p.occupant {
            Some(Some(name)) => format!("Unplug {} from the socket the log calls {port}.", shown(name)),
            Some(None) => format!("The socket the log calls {port} looks empty, so the fault is more likely in the hub or dock behind it than in a device."),
            None => format!("Unplug whatever is in the socket the log calls {port} (Lunaris could not tell what that is)."),
        }));
    }
    steps
}

fn steps_usb_overcurrent(f: &FindingFacts) -> Vec<Step> {
    let mut steps = match &f.usb {
        Some(u) if !u.ports.is_empty() => usb_port_steps(u),
        _ => vec![by_hand("Unplug what is in the USB socket that cut its power (Lunaris could not tell which socket it was).")],
    };
    steps.push(by_hand("Try another cable. If the trouble stays with that device, do not use it."));
    if let Some(u) = &f.usb {
        let empty = u.ports.iter().any(|p| p.occupant == Some(None));
        match (&u.hub_name, empty) {
            (Some(hub), _) => steps.push(by_hand(&format!("If the socket stays empty and it still happens, suspect the hub or dock {}.", shown(hub)))),
            (None, true) => steps.push(by_hand("If the socket is empty and it still happens, suspect the hub or dock behind it.")),
            _ => {}
        }
    }
    steps
}

fn steps_usb_unstable(f: &FindingFacts) -> Vec<Step> {
    let mut steps = vec![by_hand("Plug the device into another USB socket, ideally one directly on the computer rather than on a hub."), by_hand("Try another cable. If it keeps dropping out, the device or its cable is worn.")];
    if let Some(name) = f.usb.as_ref().and_then(|u| u.ports.iter().find_map(|p| p.occupant.clone().flatten())) {
        steps.insert(0, by_hand(&format!("The device in question is probably {}.", shown(&name))));
    }
    steps
}

fn steps_crash(f: &FindingFacts) -> Vec<Step> {
    let mut steps = vec![by_hand("Look under \"Programs that crashed\" on this page to see how often each one crashed.")];
    if !f.programs.iter().chain(f.crashed.iter()).any(|p| valid_word(p)) {
        steps.push(by_hand("Lunaris could not find which program this was, so the commands that need its name are left out."));
    }
    if let Some(p) = f.programs.iter().chain(f.crashed.iter()).find(|p| valid_word(p)) {
        steps.push(copy(format!("coredumpctl info {p}"), "Read the details of its newest crash in a terminal"));
        steps.push(page(Page::Apps, Some(&format!("q={p}")), "Find it in Apps (to update or remove it)"));
    }
    steps
}

fn steps_service(f: &FindingFacts) -> Vec<Step> {
    let mut steps = vec![by_hand("The lines below say why it stopped; \"Show in the log\" opens the lines around them.")];
    if let Some((unit, owner)) = f.units.first() {
        steps.extend(service_steps(unit, *owner));
    } else {
        steps.push(by_hand("Lunaris could not find which service this was, so no commands for it are shown. The lines below name it."));
    }
    steps.push(page(Page::Startup, None, "Open Startup"));
    steps
}

fn steps_snapshots(_: &FindingFacts) -> Vec<Step> {
    vec![page(Page::Snapshots, None, "Look at the snapshots, which take room too")]
}

fn kernel_driver_steps(f: &FindingFacts) -> Vec<Step> {
    let mut steps = vec![
        by_hand("Install the waiting updates (the system's, and the driver's if it comes separately) and restart the computer; warnings like this are often fixed in a newer driver or kernel."),
        page(Page::Apps, None, "See which packages are waiting in Apps"),
    ];
    let nvidia = f.kernel_origin.iter().any(|o| o.driver.as_deref().is_some_and(|d| d.starts_with("nvidia")));
    if nvidia {
        steps.push(copy("nvidia-smi --query-gpu=driver_version --format=csv,noheader", "Show NVIDIA's driver version"));
    }
    steps.push(copy("uname -r", "Show the kernel version"));
    steps.push(by_hand("If it keeps coming back, note what was running when it appeared (a game, waking from sleep, plugging in a screen or a device): that is what a bug report to the driver's makers needs."));
    steps
}

fn steps_hung_task(_: &FindingFacts) -> Vec<Step> {
    vec![
        page(Page::Drives, None, "Open Drives to see each drive's health"),
        by_hand("If a drive was unplugged, or a network drive went away, at that time, that explains it. If not and it keeps happening, back up what matters and note what was running when it froze."),
        copy("uname -r", "Show the kernel version"),
    ]
}

fn steps_kernel_warning(f: &FindingFacts) -> Vec<Step> {
    kernel_driver_steps(f)
}

fn steps_kernel_fault(f: &FindingFacts) -> Vec<Step> {
    let mut steps = vec![by_hand("Save your work and restart the computer soon: after a fault like this the system can act oddly until it restarts.")];
    steps.extend(kernel_driver_steps(f));
    steps
}

fn steps_net_firmware(_: &FindingFacts) -> Vec<Step> {
    vec![by_hand("Install or update the system's firmware package (on many systems it is called linux-firmware) and restart the computer."), page(Page::Apps, None, "See which packages are waiting in Apps")]
}

fn steps_net(_: &FindingFacts) -> Vec<Step> {
    vec![by_hand("If it keeps happening, push the network cable in at both ends or try another one, and restart the computer once.")]
}

fn steps_firmware(_: &FindingFacts) -> Vec<Step> {
    vec![by_hand("Nothing to do unless the computer also misbehaves. Then look for a firmware update from the maker of the computer or its main board.")]
}

#[cfg(test)]
#[path = "catalogue_tests.rs"]
mod tests;
