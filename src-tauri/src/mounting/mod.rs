//! Mounting and unmounting drives (version 4, Storage page), through the system's own drive service
//! (UDisks2 `Filesystem.Mount` / `Filesystem.Unmount` on the block device's object). The SYSTEM decides
//! whether a password is needed and shows its own window; Lunaris adds no elevated command.
//!
//! The rules this file keeps (the same prompt rules as the drive self-test, and it shares that code):
//! - the shared password gate is taken before any call and held until the call returns;
//! - the call has no time limit from our side and is never cancelled; a refusal ends with one plain line and
//!   no second try; Quit waits (the gate says so);
//! - the options passed are always EMPTY: the service applies its own safe defaults (no `nosuid`/`nodev`
//!   choices, no mount folder, never `force`) and the window never supplies any;
//! - the object path used in a call comes from a fresh enumeration made at click time. The window sends only an
//!   opaque id that this module issued in its last list, and it is checked against the fresh list;
//! - what may be unmounted is decided here, never by the window (see `Kind`); which drives the running system uses
//!   is also asked from the kernel (see `system`), because the service does not name every block's drive.
//!
//! All access to the drive service is behind `MountBus`, with a fake for the tests.

use crate::actionlog::{self, ActionEntry};
use crate::gate::{self, GateRefusal, PromptGate};
use crate::health::selftest::{self, BusError, Outcome, REFUSED_TEXT};
use crate::health::udisks;
use crate::paths::Paths;
use crate::runner::Runner;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

pub mod system;

/// The `action` of a line in the action log.
pub const ACTION_MOUNT: &str = "mount";
pub const ACTION_UNMOUNT: &str = "unmount";

const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
const SWAP: &str = "org.freedesktop.UDisks2.Swapspace";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";
const PARTITION: &str = "org.freedesktop.UDisks2.Partition";
const BLOCK_PREFIX: &str = "/org/freedesktop/UDisks2/block_devices/";

pub const ENCRYPTED_NOTE: &str = "Encrypted \u{2014} unlock it with your file manager first";
pub const STARTUP_NOTE: &str = "Mounted by the system at start-up";
pub const SYSTEM_NOTE: &str = "Part of the running system";
pub const BY_SYSTEM_NOTE: &str = "Mounted by the system";
/// For a drive the kernel's answers could not be followed for: it counts as the system's, but is not called that.
pub const UNSURE_NOTE: &str = "Lunaris cannot tell whether the running system uses this drive";
pub const LAYERED_NOTE: &str = "Lunaris does not unmount encrypted volumes, LVM, RAID or disk images here.";
pub const FSTAB_UNREADABLE: &str = "Could not read the system's mount list, so unmounting is switched off.";
pub const BUSY_TEXT: &str = "Something is still using this drive. Close the programs or folders using it and try again.";

/// Second, independent check beside the allow list: mount points of the running system, never unmounted from here.
const SYSTEM_MOUNTS: [&str; 12] = ["/", "/boot", "/boot/efi", "/efi", "/home", "/usr", "/var", "/nix", "/opt", "/srv", "/root", "/tmp"];
/// Anything below these is system too (`/var/log`, `/boot/efi`, `/usr/local`, `/home/<user>`...).
const SYSTEM_TREES: [&str; 10] = ["/boot/", "/usr/", "/var/", "/nix/", "/efi/", "/opt/", "/srv/", "/root/", "/tmp/", "/home/"];
/// The only places a drive Lunaris may unmount is mounted at: the system's own folder for removable and
/// user-mounted drives (more than the root itself), and the usual manual mount folder (the folder itself counts).
const ALLOWED_ROOTS: [(&[&str], usize); 3] = [(&["run", "media"], 3), (&["media"], 2), (&["mnt"], 1)];

// ---- what the drive service lists ----

/// One block device as the drive service lists it. Read-only facts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Block {
    /// The service's object path (`.../block_devices/sda2`). Holds no serial number but stays in the backend.
    pub path: String,
    /// The device file name (`/dev/sda2`).
    pub device: String,
    pub label: String,
    pub fs_type: String,
    /// The service's word for what the block holds: `filesystem`, `crypto`, `raid`, `other` or empty.
    pub usage: String,
    pub size_bytes: u64,
    pub hint_ignore: bool,
    pub has_filesystem: bool,
    pub is_swap: bool,
    pub mount_points: Vec<String>,
    /// The encrypted container this block is the unlocked view of (an object path), if any.
    pub crypto_backing: Option<String>,
    /// A member of a RAID set (an object path other than "/"), if any.
    pub md_member: bool,
    /// The physical drive's object path, when the service names one (for an unlocked view: see `crypto_backing`).
    pub drive: Option<String>,
    /// The filesystem's UUID (a member device of a multi-device filesystem shares it).
    pub uuid: String,
    /// The service lists an `fstab` entry for it.
    pub fstab: bool,
    /// The model name of the drive it lives on.
    pub drive_model: String,
    /// The serial number of the drive it lives on (empty when the drive reports none). Kept in the backend only.
    pub drive_serial: String,
    /// Where the partition sits on its drive (the service's own numbers; 0 and 0 for a block that is no partition).
    pub part_number: u32,
    pub part_offset: u64,
    /// The partition's own id in the drive's partition table. Unlike `uuid` it stays when the partition is formatted.
    pub part_uuid: String,
    /// The whole drives it lives on, as the kernel names them (see `system`); empty when that is not known.
    pub drives: BTreeSet<String>,
    /// It is a whole drive or a partition right on one: no encryption, LVM, RAID or disk image in between.
    pub direct: bool,
    /// The USB device the drive is a part of (the slots of one card reader share it); empty for any other drive.
    pub usb: String,
    /// Whether the running system uses one of those drives.
    pub system: SystemUse,
}

/// The kernel's answer to "does the running system use this drive?".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SystemUse {
    /// The kernel was not asked (made-up blocks): the drive service's own words decide.
    #[default]
    NotAsked,
    No,
    Yes,
    /// It could not be followed. Counts as the system's.
    NotKnown,
}

/// A folder that is the running system itself, not just below one (`/home`, but not `/home/maren/Games`).
pub fn is_core_mount(m: &str) -> bool {
    norm(m).is_none_or(|n| SYSTEM_MOUNTS.contains(&n.as_str()))
}

fn holds_root(b: &Block) -> bool {
    b.mount_points.iter().any(|m| norm(m).as_deref() == Some("/"))
}

/// True when the running system uses the physical drive `b` lives on, or when that cannot be traced (fail closed).
/// The drive service and the kernel are both asked, and one of them saying so is enough: the service leaves out the
/// drive of some blocks, and the kernel shows only the mounts this program can see.
fn on_system_drive(b: &Block, all: &[Block]) -> bool {
    let mine = parent_drive(b, all);
    // Same device, or the same physical drive, as the one that holds `/`.
    let on_root = |not_named: bool| {
        all.iter().filter(|o| holds_root(o)).any(|o| o.path == b.path || (!o.device.is_empty() && o.device == b.device) || match (mine, parent_drive(o, all)) {
            (Some(x), Some(y)) => x == y,
            _ => not_named,
        })
    };
    match b.system {
        SystemUse::Yes | SystemUse::NotKnown => true,
        SystemUse::No => b.drives.is_empty() || on_root(false) || all.iter().any(|o| !o.drives.is_disjoint(&b.drives) && o.mount_points.iter().any(|m| is_system_mount(m))),
        SystemUse::NotAsked => mine.is_none() || on_root(true),
    }
}

/// The same for the drive conversion helper, which never touches the system's drive: also true when the service
/// lists nothing at `/`.
pub fn on_root_drive(b: &Block, all: &[Block]) -> bool {
    !all.iter().any(holds_root) || on_system_drive(b, all)
}

/// Encryption, LVM, RAID or a disk image on a drive the service does not name. Not the system's, but Lunaris never had
/// a button for these.
fn is_layered(b: &Block, all: &[Block]) -> bool {
    b.system == SystemUse::No && !b.direct && parent_drive(b, all).is_none()
}

/// A drive in a place an owner's drive goes that is refused only because its use could not be followed.
fn is_unsure(b: &Block) -> bool {
    b.system == SystemUse::NotKnown && !b.hint_ignore && !b.mount_points.is_empty() && b.mount_points.iter().all(|m| is_allowed_mount(m))
}

/// What can be done with a block, in the words the window shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Not mounted, has a filesystem: a Mount button.
    Mount,
    /// Mounted by the owner (or by the system on request): an Unmount button.
    Unmount,
    /// An encrypted container that is not unlocked: say so, no button.
    Encrypted,
    /// Mounted because the system's table says so: no button, say so.
    Startup,
    /// Mounted by the system somewhere other than the places an owner's drive goes: no button, say so.
    BySystem,
    /// Part of the running system: no button, not shown by the window.
    System,
}

/// The object path has the shape the service gives block devices (and nothing else).
pub fn safe_block_path(p: &str) -> bool {
    p.strip_prefix(BLOCK_PREFIX).is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
}

/// A mount point written the one way: no repeated or trailing slashes, no `.` parts. `None` for anything not
/// absolute or holding `..` (it is never treated as a place Lunaris understands).
fn norm(m: &str) -> Option<String> {
    if !m.starts_with('/') {
        return None;
    }
    let mut parts = Vec::new();
    for c in m.split('/') {
        match c {
            "" | "." => {}
            ".." => return None,
            c => parts.push(c),
        }
    }
    Some(format!("/{}", parts.join("/")))
}

fn is_system_mount(m: &str) -> bool {
    match norm(m) {
        None => true,
        Some(n) => SYSTEM_MOUNTS.contains(&n.as_str()) || SYSTEM_TREES.iter().any(|t| n.starts_with(t)),
    }
}

/// The allow list: only these places hold a drive the owner mounted.
pub fn is_allowed_mount(m: &str) -> bool {
    let Some(n) = norm(m) else { return false };
    let comps: Vec<&str> = n.split('/').filter(|c| !c.is_empty()).collect();
    ALLOWED_ROOTS.iter().any(|(root, min)| comps.len() >= *min && comps.starts_with(root))
}

/// The system's own mount table, as far as it could be read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fstab {
    pub dirs: BTreeSet<String>,
    /// False when the file could not be read or understood: then nothing is unmounted.
    pub readable: bool,
}

impl Fstab {
    pub fn readable(dirs: BTreeSet<String>) -> Fstab {
        Fstab { dirs, readable: true }
    }
}

/// The physical drive a block lives on, following an unlocked view back to its container. `None` when the
/// chain cannot be followed (nothing is then assumed).
fn parent_drive<'a>(b: &'a Block, all: &'a [Block]) -> Option<&'a str> {
    let mut cur = b;
    for _ in 0..8 {
        if let Some(d) = cur.drive.as_deref() {
            return Some(d);
        }
        let backing = cur.crypto_backing.as_deref()?;
        cur = all.iter().find(|o| o.path == backing)?;
    }
    None
}

/// What may be done with `b`, given every block (`all`) and the system's mount table.
/// `None`: not offered at all (swap, a member of something else, hidden by the service, ...).
pub fn offer(b: &Block, all: &[Block], fstab: &Fstab) -> Option<Kind> {
    if b.is_swap || b.fs_type == "swap" || !safe_block_path(&b.path) {
        return None;
    }
    match b.usage.as_str() {
        "crypto" => {
            // Already unlocked (some block is its unlocked view), or hidden: nothing to say about the container.
            if b.hint_ignore || all.iter().any(|o| o.crypto_backing.as_deref() == Some(b.path.as_str())) {
                return None;
            }
            return Some(Kind::Encrypted);
        }
        "filesystem" => {}
        _ => return None,
    }
    if !b.has_filesystem || b.md_member {
        return None;
    }
    let roots: Vec<&Block> = all.iter().filter(|o| holds_root(o)).collect();
    if b.mount_points.is_empty() {
        // Another device of the filesystem that holds `/` is never mounted a second time.
        if !b.uuid.is_empty() && roots.iter().any(|o| o.path != b.path && o.uuid == b.uuid) {
            return None;
        }
        return (!b.hint_ignore).then_some(Kind::Mount);
    }
    // Mounted from here on.
    if b.hint_ignore || on_system_drive(b, all) || is_layered(b, all) || b.mount_points.iter().any(|m| is_system_mount(m)) {
        return Some(Kind::System);
    }
    let in_table = |m: &String| norm(m).is_some_and(|n| fstab.dirs.contains(&n));
    if b.fstab || b.mount_points.iter().any(in_table) {
        return Some(Kind::Startup);
    }
    // A folder name that is not valid text was decoded lossily: it counts as mounted, but is never acted on.
    if !fstab.readable || b.mount_points.iter().any(|m| m.contains('\u{fffd}')) || !b.mount_points.iter().all(|m| is_allowed_mount(m)) {
        return Some(Kind::BySystem);
    }
    Some(Kind::Unmount)
}

/// The folders of `/etc/fstab` text (the second column; `\NNN` octal escapes decoded, trailing slashes dropped).
/// A line that is neither blank, a comment nor at least two columns makes the table unreadable.
pub fn fstab_from(text: &str) -> Fstab {
    let mut dirs = BTreeSet::new();
    for l in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let Some(d) = l.split_whitespace().nth(1) else { return Fstab::default() };
        match norm(&unescape_octal(d)) {
            Some(n) => dirs.insert(n),
            // `none`/`swap` and the like are not folders; only a path that fails to normalise is skipped.
            None => false,
        };
    }
    Fstab::readable(dirs)
}

/// `\040` style escapes (any three octal digits) as the bytes they stand for.
fn unescape_octal(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c)) {
            out.push((u32::from(b[i + 1] - b'0') * 64 + u32::from(b[i + 2] - b'0') * 8 + u32::from(b[i + 3] - b'0')) as u8);
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn clean(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect::<String>().trim().to_string()
}

/// The opaque id of a block, from its object path and this install's salt: it cannot be turned back into a
/// path and says nothing about the drive.
pub fn block_id(path: &str, salt: &str) -> String {
    udisks::short_id(path, "", &format!("mount:{salt}"))
}

/// A drive as the action log names it: its label or filesystem, and its size.
fn describe(b: &Block) -> String {
    format!("{}, {}", title_of(b), crate::size::bytes(b.size_bytes))
}

fn id_ok(id: &str) -> bool {
    id.len() == 10 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// What the window shows for one block.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Row {
    pub id: String,
    /// The label, or the kind of filesystem.
    pub title: String,
    /// The drive's model name.
    pub drive: String,
    pub size_bytes: u64,
    pub kind: Kind,
    /// Where it is mounted now (the first mount folder), when it is.
    pub mount_point: Option<String>,
    /// A plain line for the rows that have no button.
    pub note: String,
}

fn title_of(b: &Block) -> String {
    let label = clean(&b.label, 40);
    if !label.is_empty() {
        return label;
    }
    match clean(&b.fs_type, 20).as_str() {
        "" => "Partition".to_string(),
        "crypto_LUKS" => "Encrypted partition".to_string(),
        t => format!("{} partition", t.to_uppercase()),
    }
}

fn row_of(b: &Block, kind: Kind, id: String) -> Row {
    let note = match kind {
        Kind::Encrypted => ENCRYPTED_NOTE,
        Kind::Startup => STARTUP_NOTE,
        Kind::BySystem => BY_SYSTEM_NOTE,
        Kind::System => SYSTEM_NOTE,
        Kind::Mount | Kind::Unmount => "",
    };
    Row {
        id,
        title: title_of(b),
        drive: clean(&b.drive_model, 60),
        size_bytes: b.size_bytes,
        kind,
        mount_point: b.mount_points.first().map(|m| clean(m, 200)).filter(|m| !m.is_empty()),
        note: note.to_string(),
    }
}

// ---- the drive service ----

/// Everything mounting needs from the drive service.
pub trait MountBus: Send + Sync {
    /// Every block device, read without a password. `None` when the service cannot be asked.
    fn blocks(&self) -> Option<Vec<Block>>;
    /// The system's own mount table (`/etc/fstab`): the folders it names, and whether it could be read.
    fn fstab(&self) -> Fstab;
    /// Mounts with EMPTY options. The system may show its password window; returns when the owner answered.
    /// Never given a time limit. Returns the folder it was mounted at, when the service says.
    fn mount(&self, object_path: &str) -> Result<String, BusError>;
    /// Unmounts with EMPTY options (never `force`). Same prompt rules.
    fn unmount(&self, object_path: &str) -> Result<(), BusError>;
}

/// The real drive service, spoken to with `busctl`.
pub struct BusctlMountBus {
    runner: Arc<dyn Runner>,
}

impl BusctlMountBus {
    pub fn new(runner: Arc<dyn Runner>) -> BusctlMountBus {
        BusctlMountBus { runner }
    }

    fn call(&self, object_path: &str, method: &str) -> Result<String, BusError> {
        if !safe_block_path(object_path) {
            return Err(BusError::Failed("that drive has an unexpected name".into()));
        }
        // `a{sv} 0`: an empty dictionary of options.
        let argv = selftest::BusctlBus::interactive(object_path, FILESYSTEM, method, &["a{sv}", "0"]);
        selftest::run_interactive(&*self.runner, &argv)
    }
}

/// Byte-array names (mount folders), decoded lossily: a folder that is not valid UTF-8 still counts as mounted.
fn byte_strings(v: Option<&Value>) -> Vec<String> {
    let one = |x: &Value| -> Option<String> {
        let bytes: Vec<u8> = x.as_array()?.iter().map(|b| b.as_u64().and_then(|n| u8::try_from(n).ok())).collect::<Option<_>>()?;
        let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
        Some(String::from_utf8_lossy(&bytes[..end]).into_owned())
    };
    v.and_then(Value::as_array).map(|a| a.iter().filter_map(one).collect()).unwrap_or_default()
}

/// The blocks out of the service's `GetManagedObjects` answer (pure, for the tests).
pub fn parse_blocks(objects: &serde_json::Map<String, Value>) -> Vec<Block> {
    let mut drive_models = std::collections::BTreeMap::new();
    let mut drive_serials = std::collections::BTreeMap::new();
    for (p, i) in objects {
        if i.get(DRIVE).is_some() {
            drive_models.insert(p.clone(), udisks::text(udisks::prop(i, DRIVE, "Model")));
            drive_serials.insert(p.clone(), udisks::text(udisks::prop(i, DRIVE, "Serial")));
        }
    }
    let mut out = Vec::new();
    for (path, i) in objects {
        if !safe_block_path(path) || i.get(BLOCK).is_none() {
            continue;
        }
        let p = |n: &str| udisks::prop(i, BLOCK, n);
        let other_object = |n: &str| p(n).and_then(Value::as_str).filter(|s| *s != "/" && !s.is_empty()).map(str::to_string);
        let fstab = p("Configuration").and_then(Value::as_array).is_some_and(|a| a.iter().any(|e| e.get(0).and_then(Value::as_str) == Some("fstab")));
        out.push(Block {
            path: path.clone(),
            device: udisks::byte_string(p("Device")).unwrap_or_default(),
            label: udisks::text(p("IdLabel")),
            fs_type: udisks::text(p("IdType")),
            usage: udisks::text(p("IdUsage")),
            size_bytes: udisks::non_neg(p("Size")).unwrap_or(0),
            hint_ignore: p("HintIgnore").and_then(Value::as_bool).unwrap_or(true),
            has_filesystem: i.get(FILESYSTEM).is_some(),
            is_swap: i.get(SWAP).is_some(),
            mount_points: byte_strings(udisks::prop(i, FILESYSTEM, "MountPoints")),
            crypto_backing: other_object("CryptoBackingDevice"),
            md_member: other_object("MDRaidMember").is_some(),
            fstab,
            drive: other_object("Drive"),
            uuid: udisks::text(p("IdUUID")),
            drive_model: other_object("Drive").and_then(|d| drive_models.get(&d).cloned()).unwrap_or_default(),
            drive_serial: other_object("Drive").and_then(|d| drive_serials.get(&d).cloned()).unwrap_or_default(),
            part_number: udisks::prop(i, PARTITION, "Number").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()).unwrap_or(0),
            part_offset: udisks::non_neg(udisks::prop(i, PARTITION, "Offset")).unwrap_or(0),
            part_uuid: udisks::text(udisks::prop(i, PARTITION, "UUID")),
            ..Block::default()
        });
    }
    out.sort_by(|a, b| a.device.cmp(&b.device).then_with(|| a.path.cmp(&b.path)));
    out
}

/// The disk service names no drive for some blocks (NVMe, with version 2.12.1). The kernel knows the model and
/// serial number of the disk such a partition sits on; `drive` stays as the service gave it.
pub fn name_from_kernel(blocks: &mut [Block], sys_block: &Path) {
    for b in blocks.iter_mut().filter(|b| b.drive.is_none() && b.drive_model.is_empty() && b.drive_serial.is_empty()) {
        let Some(name) = b.device.strip_prefix("/dev/").filter(|n| !n.is_empty() && !n.contains('/')) else { continue };
        // A partition lives inside its disk's folder; a whole disk has its own.
        let disks = std::fs::read_dir(sys_block).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok());
        let Some(disk) = disks.into_iter().find(|d| d == name || sys_block.join(d).join(name).is_dir()) else { continue };
        if let Some((serial, model)) = udisks::kernel_disk(sys_block, &disk) {
            b.drive_serial = serial.unwrap_or_default();
            b.drive_model = model;
        }
    }
}

impl MountBus for BusctlMountBus {
    fn blocks(&self) -> Option<Vec<Block>> {
        let all = udisks::call(&*self.runner, &["call", udisks::BUS, udisks::ROOT, "org.freedesktop.DBus.ObjectManager", "GetManagedObjects"])?;
        let mut blocks = parse_blocks(all.as_object()?);
        name_from_kernel(&mut blocks, Path::new("/sys/block"));
        system::mark(&mut blocks, Path::new("/"));
        Some(blocks)
    }

    fn fstab(&self) -> Fstab {
        match std::fs::read_to_string("/etc/fstab") {
            Ok(t) => fstab_from(&t),
            // No table at all is a valid state (nothing is mounted by it); any other failure is not.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Fstab::readable(BTreeSet::new()),
            Err(_) => Fstab::default(),
        }
    }

    fn mount(&self, object_path: &str) -> Result<String, BusError> {
        let out = self.call(object_path, "Mount")?;
        // `s "/run/media/..."`
        Ok(out.split_once('"').and_then(|(_, r)| r.rsplit_once('"')).map(|(m, _)| clean(m, 300)).unwrap_or_default())
    }

    fn unmount(&self, object_path: &str) -> Result<(), BusError> {
        self.call(object_path, "Unmount").map(|_| ())
    }
}

// ---- listing, mounting, unmounting ----

/// What the window's poll shows.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Listing {
    /// What holds the password gate right now, in words ("why the buttons are off").
    pub busy: Option<String>,
    pub rows: Vec<Row>,
    /// One plain line when something makes the page switch a part off (the mount table could not be read).
    pub notice: Option<String>,
}

/// One block with what the mounting rules say about it (see `Mounting::detailed`).
#[derive(Clone, Debug)]
pub struct Detailed {
    pub block: Block,
    pub kind: Option<Kind>,
    pub id: String,
    pub on_root_drive: bool,
    /// False when `on_root_drive` is only true because the drives of the running system could not be told.
    pub system_known: bool,
    pub fstab_readable: bool,
}

pub struct Mounting {
    gate: PromptGate,
    bus: Arc<dyn MountBus>,
    paths: Paths,
    salt: String,
    /// The ids of the last list, so an id that was never offered is refused before anything is asked.
    issued: Mutex<BTreeMap<String, String>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Do {
    Mount,
    Unmount,
}

impl Mounting {
    pub fn new(gate: PromptGate, bus: Arc<dyn MountBus>, paths: Paths, salt: String) -> Mounting {
        Mounting { gate, bus, paths, salt, issued: Mutex::new(BTreeMap::new()) }
    }

    fn issued(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, String>> {
        self.issued.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn log(&self, now_s: i64, what: Do, target: &str, ok: bool, message: String) {
        let action = if what == Do::Mount { ACTION_MOUNT } else { ACTION_UNMOUNT };
        let _ = actionlog::append(&self.paths, &ActionEntry { time: now_s, action: action.into(), target: target.to_string(), freed_bytes: 0, ok, message });
    }

    /// Reads the drive service (no password) and says what each filesystem offers. Remembers the ids it
    /// issued (including the rows the window does not show), replacing the earlier list.
    pub fn list(&self) -> Listing {
        let busy = self.gate.busy().map(gate::busy_text);
        let Some(blocks) = self.bus.blocks() else { return Listing { busy, rows: Vec::new(), notice: None } };
        let fstab = self.bus.fstab();
        let mut rows = Vec::new();
        let mut issued = BTreeMap::new();
        for b in &blocks {
            let Some(kind) = offer(b, &blocks, &fstab) else { continue };
            let id = block_id(&b.path, &self.salt);
            issued.insert(id.clone(), describe(b));
            if kind != Kind::System {
                rows.push(row_of(b, kind, id));
            } else if is_unsure(b) {
                rows.push(Row { note: UNSURE_NOTE.into(), ..row_of(b, Kind::BySystem, id) });
            }
        }
        *self.issued() = issued;
        Listing { busy, rows, notice: (!fstab.readable).then(|| FSTAB_UNREADABLE.to_string()) }
    }

    /// A fresh, read-only look for the drive conversion helper: every block with what `offer` says about it
    /// and the id it is mounted by. Remembers the ids like `list` does, so `mount` accepts them afterwards.
    /// `None` when the drive service cannot be asked.
    pub fn detailed(&self) -> Option<Vec<Detailed>> {
        let blocks = self.bus.blocks()?;
        let fstab = self.bus.fstab();
        let mut issued = BTreeMap::new();
        let mut out = Vec::new();
        for b in &blocks {
            let kind = offer(b, &blocks, &fstab);
            let id = block_id(&b.path, &self.salt);
            if kind.is_some() {
                issued.insert(id.clone(), describe(b));
            }
            out.push(Detailed { block: b.clone(), kind, id, on_root_drive: on_root_drive(b, &blocks), system_known: b.system != SystemUse::NotKnown && blocks.iter().any(holds_root), fstab_readable: fstab.readable });
        }
        *self.issued() = issued;
        Some(out)
    }

    pub fn mount(&self, id: &str, now_s: i64) -> Outcome {
        self.change(id, now_s, Do::Mount)
    }

    pub fn unmount(&self, id: &str, now_s: i64) -> Outcome {
        self.change(id, now_s, Do::Unmount)
    }

    /// Order: the id check (nothing is called for an id that was not offered), then the gate (busy means no
    /// call of any kind), then a fresh read-only look at the drive service, then the one call, held in the
    /// gate until it returns.
    fn change(&self, id: &str, now_s: i64, what: Do) -> Outcome {
        let known = if id_ok(id) { self.issued().get(id).cloned() } else { None };
        // Every click the program turns down is written down, naming what was asked (or "unknown drive").
        let refuse = |o: Outcome, name: &str| {
            self.log(now_s, what, name, false, format!("Refused by Lunaris: {}", o.text));
            o
        };
        let Some(name) = known else { return refuse(Outcome::new("gone", "That drive is not listed. Look at the list again."), "unknown drive") };
        let _held = match self.gate.try_begin(gate::MOUNTING) {
            Ok(g) => g,
            Err(GateRefusal::Busy(h)) => return refuse(Outcome::new("busy", gate::busy_text(h)), &name),
            Err(GateRefusal::Closing) => return refuse(Outcome::new("closing", "Lunaris is closing, so nothing was changed."), &name),
        };
        let Some(blocks) = self.bus.blocks() else { return refuse(Outcome::new("failed", "The system's drive service did not answer, so nothing was changed."), &name) };
        let fstab = self.bus.fstab();
        // The object path comes from this fresh list only: the id is looked up, never decoded.
        let Some(b) = blocks.iter().find(|b| block_id(&b.path, &self.salt) == id) else { return refuse(Outcome::new("gone", "That drive is not listed any more. Look at the list again."), &name) };
        let title = title_of(b);
        match (what, offer(b, &blocks, &fstab)) {
            (Do::Mount, Some(Kind::Mount)) | (Do::Unmount, Some(Kind::Unmount)) => {}
            (Do::Mount, Some(Kind::Unmount | Kind::Startup | Kind::BySystem | Kind::System)) => return refuse(Outcome::new("mounted", "It is already mounted."), &name),
            (Do::Mount, Some(Kind::Encrypted)) => return refuse(Outcome::new("locked", format!("{ENCRYPTED_NOTE}.")), &name),
            (Do::Unmount, Some(Kind::Mount)) => return refuse(Outcome::new("unmounted", "It is not mounted."), &name),
            (Do::Unmount, Some(Kind::Startup)) => return refuse(Outcome::new("not_allowed", format!("{STARTUP_NOTE}, so Lunaris will not unmount it.")), &name),
            (Do::Unmount, Some(Kind::BySystem)) => return refuse(Outcome::new("not_allowed", format!("{BY_SYSTEM_NOTE}, so Lunaris will not unmount it.")), &name),
            (Do::Unmount, Some(Kind::System)) if is_unsure(b) => return refuse(Outcome::new("not_allowed", format!("{UNSURE_NOTE}, so it was not unmounted.")), &name),
            (Do::Unmount, Some(Kind::System)) if is_layered(b, &blocks) && b.mount_points.iter().all(|m| is_allowed_mount(m)) => return refuse(Outcome::new("not_allowed", LAYERED_NOTE), &name),
            (Do::Unmount, Some(Kind::System)) => return refuse(Outcome::new("not_allowed", format!("{SYSTEM_NOTE}, so Lunaris will not unmount it.")), &name),
            _ => return refuse(Outcome::new("gone", "That drive is not offered any more. Look at the list again."), &name),
        }
        let words = if what == Do::Mount { "mount" } else { "unmount" };
        let folder = b.mount_points.first().cloned().unwrap_or_default();
        self.log(now_s, what, &title, true, format!("Asked the system to {words} it{}", if folder.is_empty() { String::new() } else { format!(" ({})", clean(&folder, 200)) }));
        // The one call. The gate guard `_held` lives until this function returns.
        let result = match what {
            Do::Mount => self.bus.mount(&b.path),
            Do::Unmount => self.bus.unmount(&b.path).map(|()| String::new()),
        };
        match result {
            Ok(at) => {
                let (state, text) = match what {
                    Do::Mount if at.is_empty() => ("mounted", "Mounted.".to_string()),
                    Do::Mount => ("mounted", format!("Mounted. Its folder is {at}.")),
                    Do::Unmount => ("unmounted", "Unmounted.".to_string()),
                };
                self.log(now_s, what, &title, true, if what == Do::Mount { format!("Mounted{}", if at.is_empty() { String::new() } else { format!(" at {at}") }) } else { "Unmounted".into() });
                Outcome::new(state, text)
            }
            Err(BusError::Refused) => {
                self.log(now_s, what, &title, false, format!("Refused: the system did not accept the request to {words} it"));
                Outcome::new("refused", REFUSED_TEXT)
            }
            Err(BusError::Failed(why)) => {
                let low = why.to_lowercase();
                if low.contains("busy") && what == Do::Unmount {
                    self.log(now_s, what, &title, false, "Could not unmount it: something is still using it".into());
                    return Outcome::new("in_use", BUSY_TEXT);
                }
                if low.contains("already mounted") {
                    self.log(now_s, what, &title, false, "It was already mounted".into());
                    return Outcome::new("mounted", "It is already mounted.");
                }
                if low.contains("not mounted") {
                    self.log(now_s, what, &title, false, "It was not mounted".into());
                    return Outcome::new("unmounted", "It is not mounted.");
                }
                self.log(now_s, what, &title, false, format!("Could not {words} it: {why}"));
                let tail = if why.is_empty() { String::new() } else { format!(" ({why})") };
                Outcome::new("failed", format!("The drive could not be {}ed{tail}.", words))
            }
        }
    }
}

#[cfg(test)]
mod tests;
