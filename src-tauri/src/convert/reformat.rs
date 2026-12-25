//! The commands the owner runs themselves to erase and format the drive, and how Lunaris notices that it
//! was done. Lunaris never runs any of this: it builds text from validated facts, and reads the drive
//! service afterwards.
//!
//! Safe to paste: every value that is not a fixed word is single-quoted, the label is first reduced to
//! plain letters, digits, spaces, dot, dash and underscore, and the device name has to look like a device name.

use super::ident::{locate, Located};
use super::model::Identity;
use crate::mounting::Block;
use serde::Serialize;

/// A Linux format the helper writes the commands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinuxFs {
    Btrfs,
    Ext4,
}

impl LinuxFs {
    pub fn name(self) -> &'static str {
        match self {
            LinuxFs::Btrfs => "btrfs",
            LinuxFs::Ext4 => "ext4",
        }
    }

    pub fn from_name(s: &str) -> Option<LinuxFs> {
        match s {
            "btrfs" => Some(LinuxFs::Btrfs),
            "ext4" => Some(LinuxFs::Ext4),
            _ => None,
        }
    }

    /// The longest label the format allows, in bytes.
    pub fn label_max(self) -> usize {
        match self {
            LinuxFs::Btrfs => 255,
            LinuxFs::Ext4 => 16,
        }
    }
}

/// Single quotes around a value, with any quote inside it closed, escaped and reopened.
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// A device file name that looks like one: `/dev/` and then letters, digits, `_` and `-` only.
pub fn safe_device(d: &str) -> bool {
    d.strip_prefix("/dev/").is_some_and(|r| !r.is_empty() && r.len() <= 40 && r.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
}

/// A filesystem id as NTFS, exFAT and FAT write it: hex digits and dashes only.
pub fn safe_uuid(u: &str) -> bool {
    !u.is_empty() && u.len() <= 40 && u.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

/// The drive's label as the new format may carry it: plain ASCII only, at most the format's length.
/// `None` when nothing useful is left (the label is then left out of the command).
/// The second value says whether the label had to change.
pub fn sanitise_label(label: &str, fs: LinuxFs) -> (Option<String>, bool) {
    let mut out: String = label
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-' | '.') { c } else { '_' })
        .collect();
    out = out.trim().to_string();
    out.truncate(fs.label_max());
    let out = out.trim().to_string();
    let changed = out != label;
    if out.is_empty() || out.chars().all(|c| c == '_' || c == ' ') {
        return (None, !label.trim().is_empty());
    }
    (Some(out), changed)
}

/// `931.5G` as `lsblk` writes sizes: powers of 1024, one decimal, and none when it is 0 (`32G`).
pub fn lsblk_size(bytes: u64) -> String {
    let units = ["B", "K", "M", "G", "T", "P", "E"];
    let i = (1..units.len()).rev().find(|i| bytes >> (10 * i) > 0).unwrap_or(0);
    // Tenths, rounded in lsblk's way (thousandths first).
    let (whole, rest) = (bytes >> (10 * i), bytes & ((1 << (10 * i)) - 1));
    let thousandths = (u128::from(rest) * 1000) >> (10 * i);
    let tenths = u128::from(whole) * 10 + (thousandths + 50) / 100;
    if tenths % 10 == 0 { format!("{}{}", tenths / 10, units[i]) } else { format!("{}.{}{}", tenths / 10, tenths % 10, units[i]) }
}

const COLUMNS: [&str; 7] = ["NAME", "SIZE", "FSTYPE", "LABEL", "UUID", "MODEL", "SERIAL"];

/// What the first command prints when it is the right drive: the partition with its size, format, label and id, and
/// below it the drive with its own size, model and serial number (`lsblk` prints those two for a whole drive only).
fn expected(device: &str, b: &Block, disk: Option<&Block>) -> Vec<String> {
    let plain = |s: &str| super::view::plain(s, 40);
    let name = |d: &str| d.trim_start_matches("/dev/").to_string();
    let mut part = [name(device), lsblk_size(b.size_bytes), b.fs_type.clone(), plain(&b.label), b.uuid.clone(), String::new(), String::new()];
    let (model, serial) = (plain(&b.drive_model), plain(&b.drive_serial));
    let mut rows = vec![COLUMNS.map(String::from)];
    if disk.is_some_and(|d| d.device == b.device) {
        // No partition table: it is all one line.
        (part[5], part[6]) = (model, serial);
        rows.push(part);
    } else {
        let (d, size) = disk.map_or(("its drive".to_string(), String::new()), |d| (name(&d.device), lsblk_size(d.size_bytes)));
        rows.push(part);
        rows.push([format!("\u{2514}\u{2500}{d}"), size, String::new(), String::new(), String::new(), model, serial]);
    }
    // Only the sizes stand to the right. (`lsblk` keeps more room for the id; here that would push the serial number out of sight.)
    let wide: Vec<usize> = (0..COLUMNS.len()).map(|c| rows.iter().map(|r| r[c].chars().count()).max().unwrap_or(0)).collect();
    let cell = |c: usize, t: &str| if c == 1 { format!("{t:>w$}", w = wide[c]) } else { format!("{t:<w$}", w = wide[c]) };
    rows.iter().map(|r| r.iter().enumerate().map(|(c, t)| cell(c, t)).collect::<Vec<_>>().join(" ").trim_end().to_string()).collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Cmd {
    /// What it does, in a few plain words.
    pub what: String,
    /// The text to paste.
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Plan {
    pub fs: &'static str,
    /// The check the owner runs first, the lines it should print (about), and what to do when it does not.
    pub check: Cmd,
    pub expect: Vec<String>,
    pub expect_note: String,
    /// The plain device node, shown for reading only.
    pub device: String,
    pub uuid: String,
    pub by_uuid_note: String,
    pub weak_note: Option<String>,
    pub unmount: Cmd,
    pub make: Cmd,
    /// The new id, to read afterwards (for the mount list note).
    pub read_id: Cmd,
    pub label_note: Option<String>,
    /// A note, as text only, about the system's mount list.
    pub mount_list_note: String,
    pub notes: Vec<String>,
}

/// The commands for this partition, which is on the drive `disk`. `device` comes from the drive service's fresh list,
/// never from the window.
pub fn plan(device: &str, fs: LinuxFs, b: &Block, disk: Option<&Block>, uid: u32, gid: u32, weak: bool) -> Result<Plan, String> {
    if !safe_device(device) {
        return Err("The drive's device name looks unusual, so Lunaris will not write commands for it.".into());
    }
    if !safe_uuid(&b.uuid) {
        return Err("The drive's filesystem id looks unusual, so Lunaris will not write commands for it.".into());
    }
    // The commands name the partition by its id, not by a device name that can move between boots: the id path
    // stops existing the moment the drive is formatted, so the same command cannot hit a second time.
    let dev = shell_quote(&format!("/dev/disk/by-uuid/{}", b.uuid));
    let node = shell_quote(device);
    let (label, changed) = sanitise_label(&b.label, fs);
    let label_note = match (&label, changed) {
        (Some(l), true) => Some(format!("The label was simplified to \u{201c}{l}\u{201d} because the new format keeps plain letters and digits only. Change it in the command if you like.")),
        (None, true) => Some("The drive's label could not be carried over, so the command makes no label. Add one with -L if you want it.".into()),
        _ => None,
    };
    let l_arg = label.as_ref().map(|l| format!(" -L {}", shell_quote(l))).unwrap_or_default();
    // Only what the drive really reports is asked for.
    let compare = match (b.drive_model.trim().is_empty(), b.drive_serial.trim().is_empty()) {
        (false, false) => "Compare the id, the model and the serial number.",
        (true, false) => "Compare the id and the serial number.",
        (false, true) => "Compare the id and the model; this drive reports no serial number.",
        (true, true) => "Compare the id and the size; this drive reports no model and no serial number.",
    };
    let (make_text, make_what, mut notes) = match fs {
        LinuxFs::Btrfs => (
            format!("sudo mkfs.btrfs -f{l_arg} {dev}"),
            "Erase this partition and make a btrfs filesystem on it",
            vec!["-f is needed because the partition still holds its old filesystem; it is what lets the command erase it.".to_string()],
        ),
        LinuxFs::Ext4 => (
            format!("sudo mkfs.ext4{l_arg} -E root_owner={uid}:{gid} {dev}"),
            "Erase this partition and make an ext4 filesystem on it",
            vec!["The tool may ask you to confirm because the partition holds another filesystem; answer y only if the first command showed the right drive.".to_string(), "root_owner makes your user the owner of the new drive's top folder, so Lunaris can copy the files back.".to_string()],
        ),
    };
    notes.push("If the unmount says the drive is busy, close the file manager and any program using it, then try again.".into());
    Ok(Plan {
        fs: fs.name(),
        check: Cmd { what: "Check which drive this is first".into(), text: format!("lsblk -s -o {} {dev}", COLUMNS.join(",")) },
        device: device.to_string(),
        uuid: b.uuid.clone(),
        by_uuid_note: "The commands name the drive by its id (/dev/disk/by-uuid/\u{2026}). That path stops existing the moment the partition is reformatted, so running a command again does nothing, unless a clone with the same id is connected. The short name the system gives it is for reading only.".into(),
        weak_note: weak.then(|| "This drive has no serial number of its own. Compare the model and the sizes with care before you run anything.".into()),
        expect: expected(device, b, disk),
        expect_note: format!("{compare} If anything is different, or there is an error, stop: do not run the commands below."),
        unmount: Cmd { what: "Unmount the drive".into(), text: format!("sudo umount {dev}") },
        make: Cmd { what: make_what.into(), text: make_text },
        read_id: Cmd { what: "Read the new id afterwards".into(), text: format!("lsblk -f {node}") },
        label_note,
        mount_list_note: format!("To have the system mount it at start-up, add a line like this to /etc/fstab yourself (Lunaris never edits that file): UUID=<the new id from the last command>  <a folder you made, such as /mnt/data>  {}  defaults  0  0", fs.name()),
        notes,
    })
}

/// What a fresh look says after the owner ran the commands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Detect {
    /// The service could not be asked, or the drive is not connected: plain text, nothing changes.
    Unknown(String),
    /// Same format, same id: nothing has been done yet.
    NotYet,
    /// Something is wrong; the text says what. The job stays where it is.
    Explain(String),
    /// The partition holds a new Linux filesystem.
    Reformatted { uuid: String, fs_type: String },
}

/// Said when the old id is gone and nothing else says for certain that it is the same drive.
pub const UNSURE: &str = "Lunaris cannot tell whether this is the drive you chose: the old id is gone, and another drive could look the same. If you have erased it, copy your files back yourself from the holding copy (this page shows where it is), then press \u{201c}Stop here\u{201d}.";

/// Said when a drive in the job's place has no Linux filesystem. The command from the list names the old id, which is
/// gone by now, and a card made from the same image would look the same.
const BY_HAND: &str = "If it is the drive you chose, format it as btrfs or ext4 with a disk tool and then check again: the command from the list no longer works, because the drive's old id is gone. If it is another drive, do not format it; connect yours instead.";

const LINUX_FS: [&str; 4] = ["btrfs", "ext4", "xfs", "f2fs"];

pub fn detect(old: &Identity, blocks: &[Block], salt: &str) -> Detect {
    match locate(old, blocks, salt) {
        Located::Absent => Detect::Unknown("The drive is not connected, or it is in another dock or adapter than before. Connect it the way it was and check again.".into()),
        Located::Mismatch(t) => Detect::Explain(format!("{t} Lunaris will not go on like this.")),
        Located::Unsure => Detect::Explain(UNSURE.into()),
        Located::Same(b) if b.fs_type == old.fs_type => Detect::NotYet,
        Located::Same(_) => Detect::Explain("The filesystem has a different type but the same id. Lunaris cannot be sure what happened, so it stays here.".into()),
        Located::Changed(b) => {
            if !b.has_filesystem || b.fs_type.is_empty() {
                return Detect::Explain(format!("There is no filesystem on the drive now. If the format command finished, check again in a moment. {BY_HAND}"));
            }
            if b.uuid.is_empty() || b.uuid == old.uuid {
                return Detect::Explain("The drive's id did not change, so it does not look newly formatted.".into());
            }
            if !LINUX_FS.contains(&b.fs_type.as_str()) {
                return Detect::Explain(format!("The drive that is connected now has a new filesystem, {}, and that is not a Linux format. {BY_HAND}", b.fs_type));
            }
            Detect::Reformatted { uuid: b.uuid.clone(), fs_type: b.fs_type.clone() }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::ident::identity_of;
    use crate::convert::testsupport::*;

    fn blk(label: &str) -> Block {
        Block { label: label.into(), ..ntfs_block() }
    }

    /// What a POSIX shell makes of one word (run through `printf`, which only prints).
    fn shell_word(quoted: &str) -> String {
        let out = std::process::Command::new("sh").arg("-c").arg(format!("printf %s {quoted}")).output().unwrap();
        String::from_utf8(out.stdout).unwrap()
    }

    #[test]
    fn quoting_survives_the_shell_for_awkward_text() {
        for s in ["plain", "with space", "it's", "'; rm -rf ~ #", "$(reboot)", "`id`", "a\"b", "back\\slash", "new\nline", "*", "\u{00e9}t\u{00e9}", ""] {
            assert_eq!(shell_word(&shell_quote(s)), s, "{s:?}");
        }
    }

    #[test]
    fn a_hostile_label_is_reduced_and_quoted_and_nothing_extra_is_in_the_command() {
        let hostile = "'; rm -rf ~ #";
        let p = plan("/dev/sdb2", LinuxFs::Btrfs, &blk(hostile), None, 1000, 1000, false).unwrap();
        // The label cannot contain a quote any more, and the whole command is one quoted word per value.
        assert!(!p.make.text.contains("rm -rf ~"), "{}", p.make.text);
        assert_eq!(p.make.text, "sudo mkfs.btrfs -f -L '__ rm -rf _ _' '/dev/disk/by-uuid/AAAA1111BBBB2222'");
        assert!(p.label_note.as_deref().unwrap().contains("simplified"));
        // Even the raw label, if it ever got through, would stay a single word.
        assert_eq!(shell_word(&shell_quote(hostile)), hostile);
    }

    #[test]
    fn labels_are_made_to_fit_each_format() {
        assert_eq!(sanitise_label("Games", LinuxFs::Btrfs), (Some("Games".into()), false));
        assert_eq!(sanitise_label("My Games 2", LinuxFs::Ext4), (Some("My Games 2".into()), false));
        // Spaces and trimming.
        assert_eq!(sanitise_label("  Games  ", LinuxFs::Ext4), (Some("Games".into()), true));
        // Non-ASCII letters are replaced, not passed on.
        assert_eq!(sanitise_label("Jeux \u{00e9}t\u{00e9}", LinuxFs::Btrfs), (Some("Jeux _t_".into()), true));
        // Too long for ext4 (16 bytes), fine for btrfs.
        let long = "A very long drive label indeed";
        let (e, changed) = sanitise_label(long, LinuxFs::Ext4);
        assert_eq!((e.as_deref(), changed), (Some("A very long driv"), true));
        assert_eq!(sanitise_label(long, LinuxFs::Btrfs).0.as_deref(), Some(long));
        // Nothing useful left: left out.
        assert_eq!(sanitise_label("\u{65e5}\u{672c}\u{8a9e}", LinuxFs::Btrfs), (None, true));
        assert_eq!(sanitise_label("", LinuxFs::Ext4), (None, false));
        assert_eq!(sanitise_label("a\u{7}b", LinuxFs::Ext4).0.as_deref(), Some("ab"));
        let cmds = plan("/dev/sdb2", LinuxFs::Ext4, &blk("\u{65e5}\u{672c}\u{8a9e}"), None, 1000, 1000, false).unwrap();
        assert!(!cmds.make.text.contains("-L"), "{}", cmds.make.text);
        assert!(cmds.label_note.is_some());
    }

    #[test]
    fn important_2_the_erasing_commands_name_the_partition_by_id_and_refuse_odd_ids() {
        let b = blk("Games");
        let p = plan("/dev/sdb2", LinuxFs::Ext4, &b, None, 1, 1, false).unwrap();
        for c in [&p.unmount.text, &p.make.text, &p.check.text] {
            assert!(c.contains("/dev/disk/by-uuid/AAAA1111BBBB2222") && !c.contains("/dev/sdb2"), "{c}");
        }
        assert_eq!(p.device, "/dev/sdb2");
        assert!(p.by_uuid_note.contains("stops existing") && p.weak_note.is_none());
        let weak = plan("/dev/sdb2", LinuxFs::Btrfs, &b, None, 1, 1, true).unwrap();
        assert!(weak.weak_note.unwrap().contains("no serial number of its own"));
        for bad in ["", "AB CD", "A'B", "../x", "AAAA;reboot", "g1"] {
            let x = Block { uuid: bad.into(), ..b.clone() };
            assert!(plan("/dev/sdb2", LinuxFs::Btrfs, &x, None, 1, 1, false).is_err(), "{bad:?}");
        }
        assert!(safe_uuid("1234-ABCD") && safe_uuid("0123456789abcdef"));
    }

    #[test]
    fn the_btrfs_and_ext4_commands_are_exact() {
        let b = blk("Games");
        let p = plan("/dev/sdb2", LinuxFs::Btrfs, &b, Some(&disk()), 1000, 1001, false).unwrap();
        assert_eq!(p.unmount.text, "sudo umount '/dev/disk/by-uuid/AAAA1111BBBB2222'");
        assert_eq!(p.make.text, "sudo mkfs.btrfs -f -L 'Games' '/dev/disk/by-uuid/AAAA1111BBBB2222'");
        assert_eq!(p.check.text, "lsblk -s -o NAME,SIZE,FSTYPE,LABEL,UUID,MODEL,SERIAL '/dev/disk/by-uuid/AAAA1111BBBB2222'");
        assert_eq!(p.read_id.text, "lsblk -f '/dev/sdb2'");
        let e = plan("/dev/sdb2", LinuxFs::Ext4, &b, Some(&disk()), 1000, 1001, false).unwrap();
        assert_eq!(e.make.text, "sudo mkfs.ext4 -L 'Games' -E root_owner=1000:1001 '/dev/disk/by-uuid/AAAA1111BBBB2222'");
        assert!(e.mount_list_note.contains("/etc/fstab") && e.mount_list_note.contains("never edits"));
        // Every command is text; none of them is run by this module (it has no way to).
        for c in [&p.unmount, &p.make, &p.check, &p.read_id] {
            assert!(!c.text.contains('\n'));
        }
    }

    /// The whole drive the test's partition is on.
    fn disk() -> Block {
        Block { path: format!("{BLOCKS}sdb"), device: "/dev/sdb".into(), size_bytes: 1_000_204_886_016, has_filesystem: false, uuid: String::new(), fs_type: String::new(), label: String::new(), part_number: 0, part_offset: 0, ..ntfs_block() }
    }

    #[test]
    fn the_expected_answer_has_the_model_and_serial_on_the_drives_line_and_promises_no_serial_there_is_not() {
        let b = blk("Games");
        let p = |b: &Block, d: Option<&Block>| plan(&b.device, LinuxFs::Btrfs, b, d, 1, 1, false).unwrap();
        // As lsblk prints it (tried on SATA and NVMe drives), but for wider gaps.
        assert_eq!(
            p(&b, Some(&disk())).expect,
            [
                "NAME    SIZE FSTYPE LABEL UUID             MODEL    SERIAL",
                "sdb2  931.3G ntfs   Games AAAA1111BBBB2222",
                "\u{2514}\u{2500}sdb 931.5G                               Test SSD SERIAL-ONE",
            ]
        );
        assert_eq!(p(&b, Some(&disk())).expect_note, "Compare the id, the model and the serial number. If anything is different, or there is an error, stop: do not run the commands below.");
        let bare = Block { drive_serial: String::new(), ..b.clone() };
        let q = p(&bare, Some(&disk()));
        assert!(q.expect[2].ends_with("Test SSD") && !q.expect.join("").contains("(none)"), "{:?}", q.expect);
        assert!(q.expect_note.contains("reports no serial number") && q.expect_note.contains("stop: do not run"), "{}", q.expect_note);
        // A drive without a partition table is one line.
        let whole = Block { device: "/dev/sdb".into(), part_number: 0, part_offset: 0, ..b.clone() };
        let w = p(&whole, Some(&whole)).expect;
        assert_eq!(w[1..], ["sdb  931.3G ntfs   Games AAAA1111BBBB2222 Test SSD SERIAL-ONE"]);
        // Which drive it is on is not known: no name is made up.
        assert!(p(&b, None).expect[2].starts_with("\u{2514}\u{2500}its drive"));
    }

    #[test]
    fn only_device_names_that_look_like_device_names_get_commands() {
        for ok in ["/dev/sdb2", "/dev/nvme1n1p2", "/dev/mmcblk0p1", "/dev/dm-0", "/dev/md127"] {
            assert!(safe_device(ok), "{ok}");
        }
        for bad in ["", "/dev/", "sdb2", "/dev/sdb2; reboot", "/dev/sd b", "/dev/../etc/passwd", "/dev/sdb2\n", "/dev/'x'", "/etc/passwd", "/dev/disk/by-id/x", "/dev/sd\u{e9}"] {
            assert!(!safe_device(bad), "{bad:?}");
            assert!(plan(bad, LinuxFs::Btrfs, &blk("x"), None, 1, 1, false).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn sizes_are_written_the_way_lsblk_writes_them() {
        assert_eq!(lsblk_size(512), "512B");
        assert_eq!(lsblk_size(1024), "1K");
        assert_eq!(lsblk_size(16 << 20), "16M");
        assert_eq!(lsblk_size(32 << 30), "32G");
        assert_eq!(lsblk_size((32 << 30) + (32 << 20)), "32G");
        assert_eq!(lsblk_size((32 << 30) + (100 << 20)), "32.1G");
        assert_eq!(lsblk_size((2 << 30) - 1), "2G");
        assert_eq!(lsblk_size(0), "0B");
        assert_eq!(lsblk_size(1_000_000_000_000), "931.3G");
        assert_eq!(lsblk_size(2_000_000_000_000), "1.8T");
    }

    // ---- noticing that the commands were run ----

    fn after(f: impl FnOnce(&mut Block)) -> Vec<Block> {
        let mut b = ntfs_block();
        f(&mut b);
        vec![root_block(), b]
    }

    #[test]
    fn reformat_detection_table() {
        let id = identity_of(&ntfs_block(), SALT);
        let new_btrfs = |b: &mut Block| {
            b.fs_type = "btrfs".into();
            b.uuid = "11111111-2222-3333-4444-555555555555".into();
        };
        let r = |blocks: Vec<Block>| detect(&id, &blocks, SALT);
        // Untouched: not yet.
        assert_eq!(r(after(|_| {})), Detect::NotYet);
        // A new Linux filesystem, same size and place: done.
        assert_eq!(r(after(new_btrfs)), Detect::Reformatted { uuid: "11111111-2222-3333-4444-555555555555".into(), fs_type: "btrfs".into() });
        assert!(matches!(r(after(|b| { new_btrfs(b); b.fs_type = "ext4".into(); })), Detect::Reformatted { fs_type, .. } if fs_type == "ext4"));
        // Same id but another type: Lunaris will not guess.
        assert!(matches!(r(after(|b| b.fs_type = "btrfs".into())), Detect::Explain(_)));
        // New id, still a Windows format (formatted again by Windows): explained, not accepted.
        let again = r(after(|b| { b.uuid = "NEWNTFSID".into(); }));
        assert!(matches!(&again, Detect::Explain(t) if t.contains("ntfs") && t.contains("not a Linux format") && t.contains("If it is another drive, do not format it")), "{again:?}");
        // No filesystem (a wipe without the new format yet).
        let wiped = r(after(|b| { b.has_filesystem = false; b.uuid.clear(); b.fs_type.clear(); }));
        assert!(matches!(&wiped, Detect::Explain(t) if t.contains("no filesystem") && t.contains("the command from the list no longer works")), "{wiped:?}");
        // A different size at the same place: refused.
        let sized = r(after(|b| { new_btrfs(b); b.size_bytes = 500_000_000_000; }));
        assert!(matches!(&sized, Detect::Explain(t) if t.contains("different size")), "{sized:?}");
        // A different drive at the same place and size: refused.
        let swapped = r(after(|b| { new_btrfs(b); b.drive_serial = "SOMEONE-ELSE".into(); }));
        assert!(matches!(&swapped, Detect::Explain(t) if t.contains("another serial number or model")), "a different drive is not this drive: {swapped:?}");
        // Another place on the drive: it is not this partition, and the drive is not called "not connected".
        assert!(matches!(r(after(|b| { new_btrfs(b); b.part_number = 3; b.part_offset = 999_999; })), Detect::Explain(t) if t.contains("is connected, but Lunaris does not find the partition")));
        // No serial number of its own: never "reformatted"; what to do instead is said.
        let weak = identity_of(&Block { drive_serial: String::new(), ..ntfs_block() }, SALT);
        let unsure = detect(&weak, &after(|b| { new_btrfs(b); b.drive_serial.clear(); }), SALT);
        assert!(matches!(&unsure, Detect::Explain(t) if t.contains("copy your files back yourself from the holding copy")), "{unsure:?}");
        // Gone altogether.
        assert!(matches!(r(vec![root_block()]), Detect::Unknown(t) if t.contains("not connected")));
    }

    #[test]
    fn the_same_id_on_a_different_drive_or_size_or_place_is_a_mismatch_not_the_drive() {
        let id = identity_of(&ntfs_block(), SALT);
        let blocks = |f: &dyn Fn(&mut Block)| after(|b| f(b));
        assert!(matches!(detect(&id, &blocks(&|b| b.drive_serial = "OTHER".into()), SALT), Detect::Explain(t) if t.contains("another serial number or model")));
        assert!(matches!(detect(&id, &blocks(&|b| b.size_bytes += 1), SALT), Detect::Explain(t) if t.contains("size")));
        assert!(matches!(detect(&id, &blocks(&|b| b.part_offset += 512), SALT), Detect::Explain(t) if t.contains("different place")));
        assert!(matches!(detect(&id, &blocks(&|b| b.part_number = 1), SALT), Detect::Explain(_)));
    }
}
