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
        ],
        verdict: A,
        floor: A,
        ceiling: A,
        data_loss: true,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "A part inside the computer (the memory, or the connection to a card or a drive) reported an error that it could not repair.",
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
            k(r"^amdgpu \S+: amdgpu: (?:ring \S+ timeout|GPU reset)"),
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
        rules: &[k(r"^(?:mce: )?CPU<n>: (?:Core|Package) temperature above threshold, cpu clock throttled")],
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
        id: "service_failed",
        title: "A background service failed",
        rules: &[
            one(&["systemd"], r"^\S+: Failed with result '"),
            one(&["systemd"], r"^Failed to start \S"),
            one(&["systemd"], r"^\S+: Main process exited, code="),
            one(&["systemd"], r"^\S+: Start request repeated too quickly"),
            one(&["systemd"], r"^\S+: Scheduled restart job"),
        ],
        verdict: L,
        floor: L,
        ceiling: A,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[Need::Service],
        what: "A background service (a program that runs without a window) stopped with an error or could not start.",
        impact: "Whatever it is there to do, such as syncing, backing up or connecting, is not being done until it is fixed or switched off.",
        harmless_reason: None,
        steps: steps_service,
    },
    Family {
        id: "snapshot_notice",
        title: "The snapshot tool reported a problem",
        rules: &[
            one(SNAPSHOT_SOURCES, r"^Snapshot limit mismatch"),
            one(SNAPSHOT_SOURCES, r"^.{0,100}(?:[Ee]rror|ERROR|[Ff]ailed)"),
        ],
        verdict: L,
        floor: L,
        ceiling: L,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "The tool that keeps snapshots (saved copies of the system that you can go back to) reported a problem, or found more snapshots than its limit allows.",
        impact: "Snapshots kept past the limit slowly fill the drive, and a snapshot that failed leaves you without a copy to go back to.",
        harmless_reason: None,
        steps: steps_snapshots,
    },
    Family {
        id: "net_firmware",
        title: "A network or Bluetooth chip could not load its firmware",
        rules: &[k(r"^Bluetooth: hci<n>: Failed to (?:load|download) firmware"), k(r"^iwlwifi \S+: Failed to load firmware")],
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
        title: "The firewall turned a connection away",
        rules: &[
            k(r"^\[UFW BLOCK\] IN="),
            k(r"^\[UFW AUDIT(?: INVALID)?\] IN="),
            k(r"^\[UFW LIMIT BLOCK\] IN="),
            k(r"^filter_IN_\S+_REJECT: IN="),
            k(r"^FINAL_REJECT: IN="),
        ],
        verdict: H,
        floor: H,
        ceiling: H,
        data_loss: false,
        raise_when_repeated: false,
        startup_only: false,
        needs: &[],
        what: "The firewall (the guard that decides which network traffic may come in) turned away a connection attempt.",
        impact: "Nothing bad comes of it: this is the firewall doing its job. Only if a program you use cannot connect could the block be the reason.",
        harmless_reason: Some("This is the firewall doing its job; other devices on the network often probe each other like this."),
        steps: steps_none,
    },
    Family {
        id: "sched_attrs",
        title: "A program asked for a higher priority and was refused",
        rules: &[any(r"^Failed to apply scheduling attributes to thread <n>: Operation not permitted$")],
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

fn compiled() -> &'static Vec<Vec<Regex>> {
    static C: OnceLock<Vec<Vec<Regex>>> = OnceLock::new();
    C.get_or_init(|| FAMILIES.iter().map(|f| f.rules.iter().map(|r| Regex::new(r.pattern).expect("fixed catalogue pattern")).collect()).collect())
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
    let hit = |f: &Family, regexes: &[Regex]| f.rules.iter().zip(regexes.iter()).any(|(rule, re)| source_ok(rule, source) && re.is_match(norm)) && !excluded().iter().any(|(id, re)| *id == f.id && re.is_match(norm)) && !(loader && f.id == "disk_full");
    let mut hits = FAMILIES.iter().zip(compiled()).filter(|(f, regexes)| hit(f, regexes)).map(|(f, _)| f);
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
        copy("journalctl -k -b --no-pager -g 'AER|EDAC|mce'", "Read this start-up's hardware error lines in a terminal"),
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
