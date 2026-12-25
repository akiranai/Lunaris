use super::super::{offer, on_root_drive, Fstab, Kind};
use super::*;

/// A made-up computer: `/sys`, `/proc` and `/dev` as files in a folder of the test's own.
struct Pc {
    dir: tempfile::TempDir,
    mounts: Vec<String>,
    swaps: String,
    next: u32,
}

impl Pc {
    fn new() -> Pc {
        Pc { dir: tempfile::tempdir().unwrap(), mounts: Vec::new(), swaps: "Filename Type Size Used Priority\n".into(), next: 1 }
    }

    fn put(&self, path: &str, text: &str) {
        let p = self.dir.path().join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn link(&self, to: &str, at: &str) {
        let p = self.dir.path().join(at);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(self.dir.path().join(to), p).unwrap();
    }

    /// A device file, and the kernel's number for it.
    fn dev(&mut self, name: &str, at: &str) {
        self.put(&format!("dev/{name}"), "");
        self.link(at, &format!("sys/dev/block/259:{}", self.next));
        self.put(&format!("numbers/{name}"), &format!("259:{}", self.next));
        self.next += 1;
    }

    fn number(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.path().join("numbers").join(name)).unwrap()
    }

    /// A real drive with its partitions.
    fn drive(&mut self, name: &str, parts: &[&str]) {
        self.put(&format!("sys/block/{name}/device/model"), "Example");
        std::fs::create_dir_all(self.dir.path().join(format!("sys/block/{name}/slaves"))).unwrap();
        self.dev(name, &format!("sys/block/{name}"));
        for p in parts {
            self.put(&format!("sys/block/{name}/{p}/partition"), "1");
            self.dev(p, &format!("sys/block/{name}/{p}"));
        }
    }

    /// A mapped device (encryption, LVM, RAID) on top of others.
    fn mapped(&mut self, name: &str, mapper: &str, on: &[&str]) {
        self.put(&format!("sys/block/{name}/dm/name"), &format!("{mapper}\n"));
        std::fs::create_dir_all(self.dir.path().join(format!("sys/block/{name}/slaves"))).unwrap();
        for o in on {
            self.put(&format!("sys/block/{name}/slaves/{o}/size"), "1");
        }
        self.dev(name, &format!("sys/block/{name}"));
        if !mapper.is_empty() {
            self.link(&format!("dev/{name}"), &format!("dev/mapper/{mapper}"));
        }
    }

    fn btrfs(&self, volume: &str, devices: &[&str]) {
        for d in devices {
            self.put(&format!("sys/fs/btrfs/{volume}/devices/{d}/size"), "1");
        }
    }

    /// A line of the mount table. `dev` is a device name, or a number such as `0:37`.
    fn mount(&mut self, point: &str, dev: &str, fs: &str, source: &str, options: &str) {
        let n = if dev.contains(':') { dev.to_string() } else { self.number(dev) };
        self.mounts.push(format!("{} 1 {n} / {point} rw,relatime shared:1 - {fs} {source} {options}", 20 + self.mounts.len()));
    }

    fn swap(&mut self, what: &str, kind: &str) {
        self.swaps.push_str(&format!("{what} {kind} 100 0 -2\n"));
    }

    fn write(&self) {
        self.put("proc/self/mountinfo", &(self.mounts.join("\n") + "\n"));
        self.put("proc/swaps", &self.swaps);
    }

    /// The drives in use, as words; `None` when it cannot be told.
    fn used(&self) -> Option<Vec<String>> {
        self.write();
        Kernel::read(self.dir.path())?.in_use().map(|d| d.into_iter().collect())
    }

    /// Blocks as the disk service of this PC lists them: NVMe ones without a drive. Marked by the kernel's answers.
    fn blocks(&self, list: &[(&str, &[&str])]) -> Vec<Block> {
        self.write();
        let mut v: Vec<Block> = list
            .iter()
            .map(|(name, at)| Block {
                path: format!("/org/freedesktop/UDisks2/block_devices/{}", name.replace('-', "_2d")),
                device: format!("/dev/{name}"),
                usage: "filesystem".into(),
                fs_type: "ntfs".into(),
                uuid: format!("ID-{name}"),
                size_bytes: 1 << 30,
                has_filesystem: true,
                drive: name.starts_with("sd").then(|| format!("/org/freedesktop/UDisks2/drives/{}", &name[..3])),
                mount_points: at.iter().map(|m| m.to_string()).collect(),
                ..Block::default()
            })
            .collect();
        mark(&mut v, self.dir.path());
        v
    }
}

fn names(v: &[&str]) -> Option<Vec<String>> {
    Some(v.iter().map(|s| s.to_string()).collect())
}

/// This PC's layout: btrfs with many subvolumes on an encrypted NVMe partition, `/boot` beside it, swap in memory,
/// another NVMe drive and a SATA drive with a Windows-format partition each.
fn this_pc() -> Pc {
    let mut pc = Pc::new();
    pc.drive("sda", &["sda1", "sda2"]);
    pc.drive("nvme0n1", &["nvme0n1p1", "nvme0n1p2"]);
    pc.drive("nvme1n1", &["nvme1n1p1"]);
    pc.mapped("dm-0", "luks-0", &["nvme0n1p2"]);
    std::fs::create_dir_all(pc.dir.path().join("sys/block/zram0/slaves")).unwrap();
    pc.put("sys/block/zram0/backing_dev", "none\n");
    pc.dev("zram0", "sys/block/zram0");
    pc.btrfs("0000-1111", &["dm-0"]);
    for m in ["/", "/root", "/srv", "/var/cache", "/home", "/var/log", "/var/tmp"] {
        pc.mount(m, "0:37", "btrfs", "/dev/mapper/luks-0", "rw,subvol=/@");
    }
    pc.mount("/tmp", "0:61", "tmpfs", "tmpfs", "rw");
    pc.mount("/run/user/1000/doc", "0:81", "fuse.portal", "portal", "rw");
    pc.mount("/boot", "nvme0n1p1", "vfat", "/dev/nvme0n1p1", "rw");
    pc.swap("/dev/zram0", "partition");
    pc
}

#[test]
fn this_pcs_layout_uses_one_drive_and_leaves_the_other_two() {
    let pc = this_pc();
    assert_eq!(pc.used(), names(&["nvme0n1"]));
    let ntfs = |at: &'static str| {
        let b = pc.blocks(&[("dm-0", &["/", "/home"]), ("nvme0n1p1", &["/boot"]), ("nvme0n1p2", &[]), ("sda2", &["/run/media/maren/a"]), ("nvme1n1p1", &["/run/media/maren/b"]), ("nvme0n1p3", &[at])]);
        b.iter().map(|x| (offer(x, &b, &Fstab::readable(BTreeSet::new())), on_root_drive(x, &b))).collect::<Vec<_>>()
    };
    let got = ntfs("/run/media/maren/c");
    assert_eq!(got[0], (Some(Kind::System), true), "the system itself");
    assert_eq!(got[1], (Some(Kind::System), true), "/boot");
    assert!(got[2].1, "the encrypted partition below the system");
    assert_eq!(got[3], (Some(Kind::Unmount), false), "a SATA drive, with the system on a drive the service does not name");
    assert_eq!(got[4], (Some(Kind::Unmount), false), "another NVMe drive");
    assert_eq!(got[5], (Some(Kind::System), true), "a partition the kernel does not know");
}

#[test]
fn another_partition_of_the_systems_nvme_drive_is_the_systems_whatever_the_service_leaves_out() {
    let mut pc = this_pc();
    pc.put("sys/block/nvme0n1/nvme0n1p3/partition", "3");
    pc.dev("nvme0n1p3", "sys/block/nvme0n1/nvme0n1p3");
    // The service lists neither the mounts of the system nor any drive.
    let b = pc.blocks(&[("nvme0n1p3", &["/run/media/maren/c"]), ("nvme1n1p1", &["/run/media/maren/b"])]);
    assert_eq!((b[0].system, b[1].system), (SystemUse::Yes, SystemUse::No));
    assert_eq!(offer(&b[0], &b, &Fstab::readable(BTreeSet::new())), Some(Kind::System));
    assert!(b.iter().all(|x| on_root_drive(x, &b)), "nothing at / is listed: nothing is offered to the conversion helper");
    // The kernel sees no system folder on it, the service does.
    let b = pc.blocks(&[("dm-0", &["/"]), ("sda1", &["/var"]), ("sda2", &["/run/media/maren/a"])]);
    assert_eq!(b[2].system, SystemUse::No);
    assert!(on_root_drive(&b[2], &b));
    assert_eq!(offer(&b[2], &b, &Fstab::readable(BTreeSet::new())), Some(Kind::System));
}

#[test]
fn every_way_a_system_can_be_laid_out_is_followed_to_whole_drives() {
    type Build = fn(&mut Pc);
    let two = |pc: &mut Pc| {
        pc.drive("sda", &["sda1", "sda2", "sda3"]);
        pc.drive("nvme0n1", &["nvme0n1p1", "nvme0n1p2"]);
        pc.drive("nvme1n1", &["nvme1n1p1", "nvme1n1p2"]);
    };
    let table: Vec<(&str, Build, &[&str])> = vec![
        ("the system on SATA, data on NVMe", |pc| pc.mount("/", "sda2", "ext4", "/dev/sda2", "rw"), &["sda"]),
        ("two NVMe, /home on the second", |pc| { pc.mount("/", "nvme0n1p2", "ext4", "/dev/root", "rw"); pc.mount("/home", "nvme1n1p1", "xfs", "/dev/nvme1n1p1", "rw") }, &["nvme0n1", "nvme1n1"]),
        ("LVM over two drives, encrypted below", |pc| { pc.mapped("dm-1", "crypt", &["nvme0n1p2"]); pc.mapped("dm-2", "vg-root", &["dm-1", "sda3"]); pc.mount("/", "dm-2", "ext4", "/dev/mapper/vg-root", "rw") }, &["nvme0n1", "sda"]),
        ("RAID", |pc| { pc.mapped("md0", "", &["sda1", "nvme1n1p1"]); pc.mount("/", "md0", "ext4", "/dev/md0", "rw") }, &["nvme1n1", "sda"]),
        ("a partition on a RAID", |pc| { pc.mapped("md0", "", &["sda1", "nvme1n1p1"]); pc.put("sys/block/md0/md0p1/partition", "1"); pc.dev("md0p1", "sys/block/md0/md0p1"); pc.mount("/", "md0p1", "ext4", "/dev/md0p1", "rw") }, &["nvme1n1", "sda"]),
        ("btrfs over two drives", |pc| { pc.btrfs("aaaa", &["sda2", "nvme0n1p1"]); pc.btrfs("bbbb", &["nvme1n1p1"]); pc.mount("/", "0:30", "btrfs", "/dev/sda2", "rw") }, &["nvme0n1", "sda"]),
        ("bcachefs over two drives", |pc| pc.mount("/", "0:30", "bcachefs", "/dev/sda2:/dev/nvme0n1p1", "rw"), &["nvme0n1", "sda"]),
        ("swap on the data drive", |pc| { pc.mount("/", "nvme0n1p2", "ext4", "/dev/nvme0n1p2", "rw"); pc.swap("/dev/sda3", "partition") }, &["nvme0n1", "sda"]),
        ("a swap file on the data drive", |pc| { pc.mount("/", "nvme0n1p2", "ext4", "/dev/nvme0n1p2", "rw"); pc.mount("/mnt/data", "sda3", "ext4", "/dev/sda3", "rw"); pc.swap("/mnt/data/swap\\040file", "file") }, &["nvme0n1", "sda"]),
        ("swap in memory that spills to the data drive", |pc| { pc.mount("/", "nvme0n1p2", "ext4", "/dev/nvme0n1p2", "rw"); pc.put("sys/block/zram0/backing_dev", "/dev/sda3\n"); pc.dev("zram0", "sys/block/zram0"); pc.swap("/dev/zram0", "partition") }, &["nvme0n1", "sda"]),
        ("a bind mount: /home is a folder of the data drive", |pc| { pc.mount("/", "nvme0n1p2", "ext4", "/dev/nvme0n1p2", "rw"); pc.mount("/mnt/data", "sda3", "ext4", "/dev/sda3", "rw"); pc.mount("/home", "sda3", "ext4", "/dev/sda3", "rw") }, &["nvme0n1", "sda"]),
        ("a disk image in the system, mounted in the system", |pc| { pc.mount("/", "nvme0n1p2", "ext4", "/dev/nvme0n1p2", "rw"); pc.put("sys/block/loop0/loop/backing_file", "/var/lib/app.img\n"); pc.dev("loop0", "sys/block/loop0"); pc.mount("/var/lib/app", "loop0", "squashfs", "/dev/loop0", "ro") }, &["nvme0n1"]),
        ("a disk image on the data drive, mounted in the system", |pc| { pc.mount("/", "nvme0n1p2", "ext4", "/dev/nvme0n1p2", "rw"); pc.mount("/mnt/data", "sda3", "ext4", "/dev/sda3", "rw"); pc.put("sys/block/loop0/loop/backing_file", "/mnt/data/app.img\n"); pc.dev("loop0", "sys/block/loop0"); pc.mount("/usr/local", "loop0", "squashfs", "/dev/loop0", "ro") }, &["nvme0n1", "sda"]),
        ("containers below /var and a program's own mount in /tmp are not in the way", |pc| { pc.mount("/", "nvme0n1p2", "ext4", "/dev/nvme0n1p2", "rw"); pc.mount("/var/lib/docker/overlay2/x/merged", "0:90", "overlay", "overlay", "rw,lowerdir=l/AB:l/CD,upperdir=/var/lib/docker/x/diff"); pc.mount("/tmp/.mount_App", "0:91", "fuse.App", "App", "ro") }, &["nvme0n1"]),
        ("a container on the data drive, below /var", |pc| { pc.mount("/", "nvme0n1p2", "ext4", "/dev/nvme0n1p2", "rw"); pc.mount("/mnt/data", "sda3", "ext4", "/dev/sda3", "rw"); pc.mount("/var/lib/x", "0:90", "overlay", "overlay", "rw,lowerdir=/mnt/data/a:/opt/b,upperdir=/opt/c") }, &["nvme0n1", "sda"]),
        ("a system folder in the table that is not mounted now", |pc| { pc.mount("/", "nvme0n1p2", "ext4", "/dev/nvme0n1p2", "rw"); pc.link("dev/sda1", "dev/disk/by-uuid/AB-12"); pc.put("etc/fstab", "# x\nUUID=AB-12 /boot vfat noauto 0 2\nUUID=GONE /var/old ext4 nofail 0 2\n") }, &["nvme0n1", "sda"]),
        ("swap in the table, by label, that is off now", |pc| { pc.mount("/", "nvme0n1p2", "ext4", "/dev/nvme0n1p2", "rw"); pc.link("dev/sda3", "dev/disk/by-label/my\\x20swap"); pc.put("etc/fstab", "LABEL=my\\040swap none swap defaults 0 0\n") }, &["nvme0n1", "sda"]),
        ("start files that systemd opens on first use", |pc| { pc.mount("/", "nvme0n1p2", "ext4", "/dev/nvme0n1p2", "rw"); pc.mount("/boot/efi", "0:40", "autofs", "systemd-1", "rw"); pc.put("run/systemd/generator.late/boot-efi.automount", "") }, &["nvme0n1"]),
        ("start files that are open now", |pc| { pc.mount("/", "nvme0n1p2", "ext4", "/dev/nvme0n1p2", "rw"); pc.mount("/boot", "0:40", "autofs", "systemd-1", "rw"); pc.mount("/boot", "sda1", "vfat", "/dev/sda1", "rw") }, &["nvme0n1", "sda"]),
        ("a layered root on two drives, with odd names", |pc| { pc.mount("/base,1", "sda2", "ext4", "/dev/sda2", "ro"); pc.mount("/top:2", "nvme0n1p1", "ext4", "/dev/nvme0n1p1", "rw"); pc.mount("/", "0:30", "overlay", "overlay", "rw,lowerdir=/base\\0541/a:/top\\134:2/b,upperdir=/top:2/c,workdir=/top:2/d") }, &["nvme0n1", "sda"]),
        ("Fedora Atomic: a layer of names in front of /sysroot", |pc| { pc.mount("/sysroot", "0:31", "btrfs", "/dev/sda2", "rw"); pc.btrfs("aaaa", &["sda2"]); pc.mount("/run", "0:32", "tmpfs", "tmpfs", "rw"); pc.mount("/", "0:30", "overlay", "composefs", "ro,lowerdir=/run/ostree/.private/cfsroot-lower::/sysroot/ostree/repo/objects,redirect_dir=on") }, &["sda"]),
        ("a file system with its log on another drive", |pc| pc.mount("/", "nvme0n1p2", "xfs", "/dev/nvme0n1p2", "rw,logdev=/dev/sda1,noquota"), &["nvme0n1", "sda"]),
        ("a network /home and no drive for /tmp", |pc| { pc.mount("/", "nvme0n1p2", "ext4", "/dev/nvme0n1p2", "rw"); pc.mount("/home", "0:40", "nfs4", "box:/home", "rw"); pc.mount("/tmp", "0:41", "tmpfs", "tmpfs", "rw") }, &["nvme0n1"]),
    ];
    for (name, build, want) in table {
        let mut pc = Pc::new();
        two(&mut pc);
        build(&mut pc);
        assert_eq!(pc.used(), names(want), "{name}");
    }
}

#[test]
fn a_system_that_cannot_be_followed_counts_as_on_every_drive() {
    type Build = fn(&mut Pc);
    let ok = |pc: &mut Pc| pc.mount("/", "nvme0n1p2", "ext4", "/dev/nvme0n1p2", "rw");
    let table: Vec<(&str, bool, Build)> = vec![
        ("an overlay root whose folders cannot be seen", false, |pc| { pc.mount("/run", "0:31", "tmpfs", "tmpfs", "rw"); pc.mount("/", "0:30", "overlay", "overlay", "rw,lowerdir=/run/base,upperdir=/run/top") }),
        ("an overlay root that points at itself", false, |pc| pc.mount("/", "0:30", "overlay", "overlay", "rw,lowerdir=/a:/b")),
        ("an overlay root with a layer in a place for the owner's drives", false, |pc| { pc.mount("/mnt/base", "sda2", "ext4", "/dev/sda2", "rw"); pc.mount("/", "0:30", "overlay", "overlay", "rw,lowerdir=/mnt/base") }),
        ("the system's settings laid over a folder in memory", true, |pc| { pc.mount("/run", "0:31", "tmpfs", "tmpfs", "rw"); pc.mount("/etc", "0:30", "overlay", "overlay", "rw,lowerdir=/run/etc") }),
        ("start files that something else opens on first use", true, |pc| pc.mount("/boot", "0:40", "autofs", "systemd-1", "rw")),
        ("a log device that is not there", true, |pc| pc.mount("/var", "sda1", "xfs", "/dev/sda1", "rw,logdev=/dev/sdq1")),
        ("an overlay root that says nothing", false, |pc| pc.mount("/", "0:30", "overlay", "overlay", "rw")),
        ("a root in memory", false, |pc| pc.mount("/", "0:30", "tmpfs", "tmpfs", "rw")),
        ("a network root", false, |pc| pc.mount("/", "0:30", "nfs4", "box:/root", "rw")),
        ("a ZFS root", false, |pc| pc.mount("/", "0:30", "zfs", "pool/root", "rw")),
        ("no root in the table", false, |pc| pc.mount("/home", "sda3", "ext4", "/dev/sda3", "rw")),
        ("/home on something that names no device", true, |pc| pc.mount("/home", "0:30", "fuse.mergerfs", "a:b", "rw")),
        ("/usr laid over a folder that cannot be seen", true, |pc| { pc.mount("/run", "0:31", "tmpfs", "tmpfs", "rw"); pc.mount("/usr", "0:30", "overlay", "sysext", "ro,lowerdir=/run/a:/usr") }),
        ("/var/log on ZFS", true, |pc| pc.mount("/var/log", "0:30", "zfs", "pool/log", "rw")),
        ("a mapped device with nothing below it", true, |pc| { pc.mapped("dm-9", "lost", &[]); pc.mount("/var", "dm-9", "ext4", "/dev/mapper/lost", "rw") }),
        ("a mapped device on one that is not there", true, |pc| { pc.mapped("dm-9", "lost", &["sdq1"]); pc.mount("/var", "dm-9", "ext4", "/dev/mapper/lost", "rw") }),
        ("mapped devices in a ring", true, |pc| { pc.mapped("dm-8", "a", &["dm-9"]); pc.mapped("dm-9", "b", &["dm-8"]); pc.mount("/var", "dm-9", "ext4", "/dev/mapper/b", "rw") }),
        ("a RAID with one member that cannot be followed", true, |pc| { pc.mapped("md0", "", &["sda1", "sdq1"]); pc.mount("/home", "md0", "ext4", "/dev/md0", "rw") }),
        ("a network disk", true, |pc| { pc.put("sys/block/nbd0/size", "1"); pc.dev("nbd0", "sys/block/nbd0"); pc.mount("/home", "nbd0", "ext4", "/dev/nbd0", "rw") }),
        ("btrfs the kernel lists no volume for", true, |pc| pc.mount("/home", "0:30", "btrfs", "/dev/sda2", "rw")),
        ("a device number the kernel does not know", true, |pc| pc.mount("/home", "8:77", "ext4", "/dev/sdq1", "rw")),
        ("a disk image without its file", true, |pc| { pc.put("sys/block/loop0/size", "1"); pc.dev("loop0", "sys/block/loop0"); pc.mount("/opt", "loop0", "ext4", "/dev/loop0", "rw") }),
        ("/home that opens on first use, from who knows where", true, |pc| pc.mount("/home", "0:30", "autofs", "systemd-1", "rw")),
        ("swap that cannot be followed", true, |pc| pc.swap("/dev/sdq3", "partition")),
        ("a mount table line that is not understood", true, |pc| pc.mounts.push("rubbish".into())),
    ];
    for (name, root_too, build) in table {
        let mut pc = Pc::new();
        pc.drive("sda", &["sda1", "sda2", "sda3"]);
        pc.drive("nvme0n1", &["nvme0n1p1", "nvme0n1p2"]);
        if root_too {
            ok(&mut pc);
            assert!(pc.used().is_some(), "{name}: without it all is known");
        }
        build(&mut pc);
        assert_eq!(pc.used(), None, "{name}");
        let b = pc.blocks(&[("nvme0n1p2", &["/"]), ("sda2", &["/run/media/maren/a"])]);
        assert!(b.iter().all(|x| x.system == SystemUse::NotKnown && on_root_drive(x, &b)), "{name}");
        assert_eq!(offer(&b[1], &b, &Fstab::readable(BTreeSet::new())), Some(Kind::System), "{name}");
    }
}

#[test]
fn no_mount_table_at_all_means_not_known() {
    let pc = this_pc();
    let mut b = pc.blocks(&[("sda2", &["/mnt/a"])]);
    assert_eq!(b[0].system, SystemUse::No);
    std::fs::remove_file(pc.dir.path().join("proc/self/mountinfo")).unwrap();
    mark(&mut b, pc.dir.path());
    assert_eq!((b[0].system, b[0].direct), (SystemUse::NotKnown, false));
}

#[test]
fn encryption_lvm_raid_and_images_are_not_right_on_a_drive() {
    let mut pc = this_pc();
    pc.mapped("dm-5", "vault", &["nvme1n1p1"]);
    pc.mapped("md7", "", &["sda1"]);
    pc.put("sys/block/loop3/loop/backing_file", "/run/media/maren/a/disk.img\n");
    pc.dev("loop3", "sys/block/loop3");
    pc.mount("/run/media/maren/a", "sda2", "ntfs3", "/dev/sda2", "rw");
    let b = pc.blocks(&[("sda", &[]), ("sda2", &[]), ("nvme1n1p1", &[]), ("dm-5", &["/run/media/maren/v"]), ("md7", &[]), ("loop3", &[]), ("zram0", &[]), ("sdq1", &[])]);
    let got: Vec<(bool, Vec<&str>, SystemUse)> = b.iter().map(|x| (x.direct, x.drives.iter().map(String::as_str).collect(), x.system)).collect();
    use SystemUse::*;
    assert_eq!(got, [(true, vec!["sda"], No), (true, vec!["sda"], No), (true, vec!["nvme1n1"], No), (false, vec!["nvme1n1"], No), (false, vec!["sda"], No), (false, vec!["sda"], No), (false, vec![], NotKnown), (false, vec![], NotKnown)]);
}

#[test]
fn two_kernel_disks_of_one_real_drive_are_one_drive() {
    let mut pc = Pc::new();
    pc.drive("nvme0n1", &["nvme0n1p1"]);
    pc.drive("nvme0n2", &["nvme0n2p1"]);
    pc.drive("nvme10n1", &["nvme10n1p1"]);
    pc.mount("/", "nvme0n1p1", "ext4", "/dev/nvme0n1p1", "rw");
    let b = pc.blocks(&[("nvme0n1p1", &["/"]), ("nvme0n2p1", &[]), ("nvme10n1p1", &[])]);
    assert_eq!(b.iter().map(|x| x.system).collect::<Vec<_>>(), [SystemUse::Yes, SystemUse::Yes, SystemUse::No]);
    let one = |n: &str| real_drives(&Drives::from([n.to_string()])).pop_first().unwrap();
    assert_eq!([one("mmcblk0boot1"), one("mmcblk0"), one("sda"), one("vdb")], ["mmcblk0", "mmcblk0", "sda", "vdb"].map(String::from));
}

#[test]
fn the_slots_of_one_card_reader_are_one_usb_device_and_two_docks_are_two() {
    let mut pc = Pc::new();
    let usb = "sys/devices/pci0000:00/0000:00:14.0/usb2";
    for (name, at) in [("sdb", "2-1/2-1:1.0/host6/target6:0:0/6:0:0:0"), ("sdc", "2-1/2-1:1.0/host6/target6:0:0/6:0:0:1"), ("sr0", "2-1/2-1:1.1/host7/target7:0:0/7:0:0:0"), ("sdd", "2-4/2-4.1/2-4.1:1.0/host8/target8:0:0/8:0:0:0")] {
        let real = format!("{usb}/{at}/block/{name}");
        pc.put(&format!("{real}/device/model"), "Example");
        pc.put(&format!("{real}/{name}1/partition"), "1");
        pc.link(&real, &format!("sys/block/{name}"));
    }
    pc.drive("sda", &["sda1"]);
    pc.mount("/", "sda1", "ext4", "/dev/sda1", "rw");
    let b = pc.blocks(&[("sdb", &[]), ("sdb1", &[]), ("sdc1", &[]), ("sr0", &[]), ("sdd1", &[]), ("sda1", &["/"])]);
    let at: Vec<&str> = b.iter().map(|x| x.usb.rsplit_once("usb2").map_or(x.usb.as_str(), |(_, r)| r)).collect();
    assert_eq!(at, ["/2-1", "/2-1", "/2-1", "/2-1", "/2-4/2-4.1", ""]);
}

#[test]
fn a_folder_is_followed_to_its_real_drives() {
    let pc = this_pc();
    pc.write();
    let on = |p: &str| drives_of_folder(Path::new(p), pc.dir.path()).map(|d| d.into_iter().collect::<Vec<_>>());
    assert_eq!(on("/home/maren/copies"), Some(vec!["nvme0".to_string()]));
    assert_eq!(on("/tmp/x"), None, "in memory");
    let mut pc = this_pc();
    pc.mount("/mnt/other\\040half", "sda1", "ext4", "/dev/sda1", "rw");
    pc.write();
    assert_eq!(drives_of_folder(Path::new("/mnt/other half/x"), pc.dir.path()), Some(BTreeSet::from(["sda".to_string()])));
}
