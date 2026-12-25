//! Names in plain sentences: somebody's own computers and addresses (`connect to host holt-nas port 22`, `Could not
//! resolve host: cloud.holt.example`), and the person in front of an e-mail address. Names of well-known servers stay,
//! because they say what a program was doing; any other goes.

use super::files::AROUND;
use super::private::{ordinary, quote_closes, word, NAME, OPENING, STATUS};
use super::spoken::THINGS;
use regex::Regex;
use std::sync::OnceLock;

struct Patterns {
    own: Regex,
    after: [Regex; 4],
    before: Regex,
    mail: Regex,
}

fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| {
        let re = |s: &str| Regex::new(s).expect("fixed pattern");
        // What may stand between the lead and the name: other words for a computer, a colon, an opening quote, `https://`.
        const TO: &str = r"(?:(?:the|a|de|het|een|dem|der|den|einem|einer|le|la|dns|remote|host[ \t]?name|host|address|name|server|peer|node|machine|computer|at|domain)\b[ \t]*:?[ \t]*){0,4}(?:[a-z][a-z0-9+.-]*://)?[\x22'`(<\[\x{201c}\x{2018}\x{ab}\x{201e}]*(?:[a-z][a-z0-9+.-]*://)?";
        const HOST: &str = r"((?:\w|<n>)(?:[\w-]|<n>)*(?:\.(?:[\w-]|<n>)+)*)";
        Patterns {
            // Endings that only a home network, a private network or a rented name has.
            own: re(r"(?i)((?:(?:[\w-]|<n>)+\.)+(?:local|lan|home|internal|intranet|corp|localdomain|home\.arpa|fritz\.box|speedport\.ip|ts\.net|beta\.tailscale\.net|zerotier\.net|duckdns\.org|dyndns\.org|ddns\.net|no-ip\.(?:org|com|biz)|hopto\.org|zapto\.org|sytes\.net|dynv6\.net|dynu\.net|freeddns\.org|myfritz\.net|synology\.me|myqnapcloud\.com|mooo\.com|nip\.io|sslip\.io|selfhost\.(?:eu|de)|spdns\.(?:de|org)|goip\.de|ngrok\.io|ngrok-free\.app))\b"),
            after: [
                // Any word here that is no common one is a name.
                re(&format!(r"(?i)(?:\b(?:re)?connect(?:ed|ing|ion|s)?[ \t]+to|\b(?:disconnected|connections?)[ \t]+from|\bverb(?:indung|unden|inden)[ \t]+(?:zu|mit|met)|\bverb(?:inding|onden)[ \t]+met|\bconnexion[ \t]+(?:à|avec)|\bhostname set to|\b(?:resolve|resolving|host(?:name)?)[ \t]+|\bE(?:CONNREFUSED|CONNRESET|HOSTUNREACH|TIMEDOUT|NOTFOUND)[ \t]+|\bdial[ \t]+(?:tcp|udp)[46]?[ \t]+|\bUnknownHostException:|\b(?:to|from|on|at|unknown|no such|reach|resolve|resolving|ping|find|contact)[ \t]+(?:the[ \t]+|remote[ \t]+)?(?:host[ \t]?name|host|server)\b[ \t]*:?|\bhost(?:[ \t]?name)?(?:[ \t]+address)?[ \t]*[:=]|\baddress:|\bname or service not known:|\bname resolution:|\bno such host:|\bnot resolve[ \t]+(?:host[ \t]?name|host|server|address|domain)\b[ \t]*:?|\bgetaddrinfo[ \t]+(?:E[A-Z_]+[ \t]+)|\b(?:nslookup|gethostbyname)[ \t]+|@(?:tcp[46]?|udp)\()[ \t]*{TO}{HOST}")),
                // Here only one that looks like a computer's name, or a line about looking one up.
                re(&format!(r"(?i)\b(?:resolv(?:e|es|ed|ing|er|ution)|lookup|look(?:ing)? up|host|server|endpoint|peer|gateway|remote|connect|ping|mirror|question|handshake with|valid for)[ \t]*:?[ \t]+{TO}{HOST}")),
                re(&format!(r"(?i)\b(?:name|dns)[ \t]+(?:lookup|query|resolution)[ \t]+(?:failed[ \t]+|error[ \t]+)?(?:for|of)[ \t]+{TO}{HOST}")),
                // `http://holt-nas/`: an address without a dot is somebody's own.
                re(r"(?i)\b(?:https?|wss?|s?ftp|ssh|smb|nfs|mqtts?|rtsp|tcp|udp|ldaps?|imaps?|smtps?|rediss?|mysql|mongodb|postgres(?:ql)?|vnc|rdp)://((?:[\w-]|<n>)+)(?:[:/?#\s\x22'`)\]>,;]|$)"),
            ],
            // `holt-nas: Name or service not known`
            before: re(&format!(r"(?i)(?:^|[^\w.-]){HOST}(?::\d+)?[\x22'`)\]]*:?[ \t]*\(?(?:name or service not known|temporary failure in name resolution|no address associated with|nodename nor servname|no such host|host not found|unknown host)")),
            mail: re(r"[ \t]*[<(](?:mailto:)?\[e-mail removed\]"),
        }
    })
}

/// Servers everybody knows: package mirrors, distributions, and the big services programs talk to. A name counts when it
/// is one of these or ends with a dot and one of these.
const PUBLIC: &[&str] = &[
    // distributions, desktops and where their packages come from
    "archlinux.org", "pkgbuild.com", "archlinuxarm.org", "cachyos.org", "manjaro.org", "endeavouros.com", "garudalinux.org", "artixlinux.org", "debian.org", "debian.net", "ubuntu.com", "canonical.com", "launchpad.net", "launchpadcontent.net", "linuxmint.com", "fedoraproject.org", "fedoraproject.com", "fedorapeople.org", "rpmfusion.org", "redhat.com", "centos.org", "opensuse.org", "suse.com", "gentoo.org", "nixos.org",
    "voidlinux.org", "alpinelinux.org", "system76.com", "pop-os.org", "zorinos.com", "kali.org", "raspberrypi.com", "raspberrypi.org", "bazzite.gg", "nobaraproject.org", "kernel.org", "freedesktop.org", "kde.org", "gnome.org", "flathub.org", "fwupd.org", "snapcraft.io", "snapcraftcontent.com", "appimage.org", "gnu.org", "x.org", "winehq.org", "videolan.org", "torproject.org", "rackspace.com", "leaseweb.net", "kumi.systems", "chaotic.cx",
    // code and packages of programming languages
    "github.com", "githubusercontent.com", "githubassets.com", "github.io", "ghcr.io", "gitlab.com", "gitlab.io", "codeberg.org", "bitbucket.org", "sourceforge.net", "sf.net", "docker.io", "docker.com", "quay.io", "gcr.io", "npmjs.org", "npmjs.com", "yarnpkg.com", "nodejs.org", "pypi.org", "pythonhosted.org", "python.org", "crates.io", "rust-lang.org", "rubygems.org", "golang.org", "go.dev", "apache.org", "maven.org", "gradle.org", "jetbrains.com", "visualstudio.com", "vscode.dev",
    "huggingface.co", "jsdelivr.net", "unpkg.com",
    // networks that carry other people's pages, names and time
    "cloudflare.com", "cloudflare.net", "cloudflare-dns.com", "one.one.one.one", "quad9.net", "opendns.com", "adguard.com", "adguard-dns.com", "nextdns.io", "akamai.net", "akamaized.net", "akamaihd.net", "akamaiedge.net", "edgekey.net", "edgesuite.net", "fastly.net", "fastlylb.net", "cloudfront.net", "amazonaws.com", "amazon.com", "azureedge.net", "azure.com", "azurewebsites.net", "windows.net", "googleapis.com", "googleusercontent.com", "gstatic.com", "gvt1.com", "gvt2.com", "1e100.net",
    "ntp.org", "nist.gov", "letsencrypt.org", "lencr.org", "digicert.com", "sectigo.com", "globalsign.com",
    // big services
    "google.com", "dns.google", "youtube.com", "ytimg.com", "googlevideo.com", "ggpht.com", "gmail.com", "microsoft.com", "microsoftonline.com", "live.com", "outlook.com", "office.com", "office365.com", "msftconnecttest.com", "bing.com", "skype.com", "apple.com", "icloud.com", "mozilla.org", "mozilla.com", "mozilla.net", "firefox.com", "duckduckgo.com", "yahoo.com", "facebook.com", "fbcdn.net", "instagram.com", "whatsapp.com", "whatsapp.net", "signal.org", "telegram.org", "t.me", "matrix.org",
    "discord.com", "discord.gg", "discordapp.com", "discordapp.net", "discord.media", "slack.com", "zoom.us", "reddit.com", "twitter.com", "x.com", "twitch.tv", "ttvnw.net", "jtvnw.net", "netflix.com", "nflxvideo.net", "spotify.com", "scdn.co", "spotifycdn.com", "wikipedia.org", "wikimedia.org", "dropbox.com", "dropboxapi.com", "paypal.com", "anthropic.com", "claude.ai", "openai.com", "open-meteo.com", "openstreetmap.org",
    "nordvpn.com", "mullvad.net", "protonvpn.com", "protonvpn.ch", "proton.me", "tailscale.com", "syncthing.net", "bitwarden.com",
    // games
    "steampowered.com", "steamcommunity.com", "steamstatic.com", "steamcontent.com", "steamserver.net", "steamgames.com", "steam-chat.com", "valvesoftware.com", "valve.net", "epicgames.com", "epicgames.dev", "unrealengine.com", "gog.com", "gog-statics.com", "ea.com", "origin.com", "ubisoft.com", "ubi.com", "battle.net", "blizzard.com", "riotgames.com", "rockstargames.com", "playstation.net", "playstation.com", "xboxlive.com", "xbox.com", "nintendo.net", "minecraft.net", "mojang.com", "minecraftservices.com", "roblox.com",
    "hoyoverse.com", "mihoyo.com", "protondb.com", "lutris.net", "nexusmods.com", "easyanticheat.net", "battleye.com", "unity3d.com",
    // hardware
    "nvidia.com", "amd.com", "intel.com", "lenovo.com", "dell.com", "hp.com", "asus.com", "logitech.com", "corsair.com", "razer.com",
];

/// Words behind `connect to`, `host` and the like that are no computer's name, besides the ones other rules know.
const COMMON: &[&str] = &[
    "localhost", "this-pc", "user", "static", "transient", "platform", "high", "low", "ovsdb", "shim", "github", "google", "basic", "bearer", "digest", "negotiate", "ntlm", "ip6-localhost", "localhost4", "localhost6", "accessibility", "accountsservice", "agent", "agents", "api", "app", "apps", "application", "audio", "auth", "authentication", "avahi", "avahi-daemon", "bluetoothd", "bluez", "bolt", "boltd", "bridge", "browser", "camera", "certificate", "chrome", "chromium", "client", "clients", "cloud", "colord", "compositor", "container", "containerd", "controller", "cpu", "crash", "cups", "cupsd", "d-bus", "dbus", "dbus-daemon", "dbus-broker",
    "debug", "debugger", "desktop", "devtools", "discord", "discovery", "dock", "docker", "dockerd", "docker-desktop", "domain", "emulator", "endpoint", "engine", "environment", "extension", "feed", "filesystem", "firefox", "flatpak", "frontend", "fwupd", "game", "games", "gamemode", "gamemoded", "gamescope", "gdm", "geoclue", "gnome-shell", "gpg-agent", "gpu", "greeter", "group", "guest", "gvfs", "gvfsd", "hardware", "helper", "home", "hyprland", "icon", "id", "im", "image", "include", "input", "instance", "interface", "ipc", "irq",
    "jack", "journal", "journald", "kded", "kernel", "keyring", "kwallet", "kwalletd", "kwin", "ldap", "level", "library", "license", "libvirt", "libvirtd", "lockdownd", "logind", "machine", "mail", "main", "master", "media", "memory", "messagebus", "metrics", "microphone", "mir", "mirror", "module", "modemmanager", "mpd", "mpris", "mullvad", "mysql", "networkmanager", "mysqld", "mariadb", "node", "notification", "notifications", "notifier", "nvidia", "obs", "os", "package", "parent", "pci", "pipewire", "pipewire-pulse", "pipe", "plasma", "plasmashell", "plugins", "polkit", "polkitd", "polkit-agent", "portal", "postgres", "postgresql",
    "power", "printer", "print", "program", "protocol", "proxy", "pulse", "pulseaudio", "qemu", "quickshell", "rabbitmq", "reader", "redis", "reference", "references", "registry", "relay", "renderer", "resource", "root", "rtkit", "sandbox", "scheduler", "screen", "sddm", "self", "sensor", "shell", "side", "smtp", "snapd", "sound", "speech", "speech-dispatcher", "speaker", "ssh", "ssh-agent", "sshd", "steam", "steamwebhelper", "steamvr", "stream", "stdin", "storage", "switch", "sync", "symbol", "symbols", "syslog", "systemd", "systemd-journald", "systemd-logind",
    "systemd-resolved", "systemd-networkd", "systemd-udevd", "terminal", "theme", "them", "thread", "time", "tray", "tunnel", "udev", "udevd", "udisks", "udisksd", "udisks2", "uid", "unix", "upower", "upowerd", "upstream", "url", "uri", "usb", "usbmuxd", "varlink", "version", "video", "virtualbox", "wallet", "wayland", "wayland-0", "wayland-1", "web", "webkit", "websocket", "weston", "window", "wine", "wineserver", "wineboot", "wireplumber", "worker", "workers", "x", "x11", "xcb", "xorg", "xserver", "x-server", "xwayland", "xdg-desktop-portal", "zeitgeist", "crtc", "dp", "edp", "hdmi", "hdmi-a", "dvi", "dvi-d", "vga", "lvds", "a", "b", "c", "d", "card", "sink", "source", "eth", "enp", "wlan", "wlo", "wlp", "eno", "tun", "tap", "br", "virbr", "docker0", "veth", "sda", "nvme", "tty", "pts",
    "anything", "something", "nothing", "none", "you", "me", "us", "you're", "due", "invalid", "dependency", "dependencies", "conflict", "conflicts", "import", "imports", "merge", "keysym", "path", "paths", "relocation", "bundle", "metadata", "manifest", "selector", "backend", "label", "address", "addresses", "class", "alias", "executable", "font", "drive", "disk", "volume", "mount", "dep", "deps", "type", "field", "variable", "macro", "ambiguity", "issue", "issues", "problem", "problems", "collision", "table", "options", "arguments", "function", "getaddrinfo", "curl", "wget", "git", "getent", "resolver", "configured", "specified", "requested", "given", "empty", "null", "0x",
    "failed", "failing", "refused", "loss", "closed", "opened", "open", "established", "expected", "reported", "says", "said", "returned", "responded", "sent", "received", "accepted", "supports", "running", "names",
    "full", "some", "your", "which", "different", "second", "more", "upper", "lower", "computer", "adapter", "process", "processes", "okay", "idle", "busy", "offline", "alive", "dead", "gone", "back", "later", "soon", "today", "identification", "entry", "entries", "folder", "map", "message", "response", "responses", "reply", "data", "buffer", "queue", "headset", "headphone", "keyboard",
    "mouse", "gamepad", "joystick", "scanner", "phone", "tablet", "partition", "firewall", "hub", "ntp", "http", "https", "ftp", "smb", "nfs", "tls", "ssl", "tcp", "udp", "public", "private", "default", "custom", "valid", "allowed", "opening", "closing", "killed", "restarting", "reloading", "reload", "restart", "libraries", "classes", "property", "properties", "argument", "command",
    "texture", "shader", "model", "asset", "pointer", "offset", "aliases", "token", "identity", "account", "seat", "logout", "password", "signature", "permission", "policy", "policies", "capability", "capabilities", "cluster", "pod", "repository", "repositories", "upgrade", "spotify", "telegram", "zoom", "slack", "teams", "amd", "intel", "gnome", "kde", "alsa", "podman", "runtime",
    "launcher", "supervisor", "allocator", "loader", "linker", "compiler", "profiler", "listener", "dispatcher", "emitter", "consumer", "producer", "publisher", "subscriber", "hostname", "zone", "record", "queries", "question", "answer", "zram", "speed", "super", "pcie", "sata", "scsi", "typec", "thunderbolt", "low-speed", "hidraw", "evdev", "libinput", "gpio", "i2c", "firmware",
    "bios", "acpi", "tpm", "battery", "charger",
    "accepting", "accepts", "acquired", "adding", "allocated", "also", "assigned", "attached", "belongs", "big", "binding", "boot", "booted", "booting", "bound", "complete", "configuring", "contains", "crashed", "crashing", "creating", "deleting", "denies", "deny", "denying", "detached", "detaching", "disabling", "doesn't", "double", "either", "enabling", "ending", "exited", "exiting",
    "exits", "fails", "fast", "few", "finishing", "freed", "halt", "halted", "hangs", "hibernate", "how", "hung", "initialised", "initialized", "initializing", "installed", "installing", "isn't", "isn", "doesn", "didn", "wasn", "couldn", "large", "little", "loading", "long", "mapping", "match", "matches", "matching", "mounted", "multiple", "neither", "off", "onto", "poweroff", "provides", "providing", "reachable", "reboot",
    "rebooting", "receives", "receiving", "refuses", "refusing", "registered", "registering", "rejecting", "rejects", "released", "removed", "removing", "reporting", "reports", "requesting", "resetting", "responding", "resume", "resumed", "returning", "sending", "set", "several", "short", "shutdown", "shutting", "single", "sleep", "sleeping", "slow", "small", "stalled", "supplied",
    "suspend", "suspended", "under", "unless", "unloaded", "unloading", "unlocked", "unmounted", "unregistered", "unused", "updating", "used", "uses", "verified", "wake", "wakeup", "what", "where", "whether", "who", "why", "within", "zero",
];

/// Endings that make a dotted word a file, a unit or a piece of code and no computer.
const ENDINGS: &[&str] = &["service", "socket", "target", "mount", "automount", "timer", "slice", "scope", "device", "path", "swap", "so", "sock", "conf", "cfg", "ini", "json", "xml", "yaml", "yml", "toml", "js", "mjs", "ts", "py", "sh", "qml", "cpp", "cc", "c", "h", "hpp", "rs", "go", "java", "class", "jar", "lua", "log", "desktop", "db", "sqlite", "exe", "dll", "bin", "ko", "lock", "pid", "txt", "html", "css", "php", "cgi", "base", "core", "connect", "server", "client"];

/// `org.kde.kwalletd6`, `com.example.App`: a name the other way round, as programs have on the bus.
fn bus_name(name: &str) -> bool {
    let mut parts = name.split('.');
    let first = parts.next().unwrap_or("");
    let last = name.rsplit('.').next().unwrap_or("");
    const ZONES: &[&str] = &["com", "net", "org", "io", "eu", "dev", "app", "xyz", "example", "test", "family", "cloud", "info", "site", "online", "tech", "pro", "biz", "name", "page", "live", "space", "store", "shop", "club", "one", "world", "house", "zone", "network", "host", "local", "lan", "home", "internal"];
    ["org", "com", "net", "io", "de", "fr", "eu", "dev", "app", "ca", "nl", "be", "uk", "ru", "me", "page", "im", "re", "sh", "xyz", "md", "tv"].contains(&first) && (last.contains(char::is_uppercase) || !(ZONES.contains(&last) || last.len() == 2))
}

fn public(name: &str) -> bool {
    let low = name.to_lowercase();
    let first = low.split('.').next().unwrap_or("");
    ["mirror", "mirrors"].contains(&first) || PUBLIC.iter().any(|p| low.strip_suffix(p).is_some_and(|head| head.is_empty() || head.ends_with('.')))
}

/// Whether `name`, which stands where a computer's name stands, is one of somebody's own. `sure`: any word there is a
/// name; else only one that looks like it.
fn own_server(name: &str, sure: bool, port: bool) -> bool {
    let low = name.to_lowercase();
    let letters = low.replace("<n>", "").chars().any(char::is_alphabetic);
    let stem = low.trim_end_matches(|c: char| c.is_ascii_digit());
    // `5G` is a kind of network.
    let short = low.starts_with(|c: char| c.is_ascii_digit()) && low.chars().filter(|c| c.is_alphabetic()).count() < 2;
    if !letters || short || low.starts_with("0x") || low.starts_with("this-pc") || low.starts_with("localhost") {
        return false;
    }
    if name.contains('.') {
        let ending = low.rsplit('.').next().unwrap_or("");
        let odd = ending.len() < 2 || ending.contains(|c: char| c.is_ascii_digit() || c == '_') || ENDINGS.contains(&ending);
        return !(odd || low.ends_with("docker.internal") || bus_name(name) || public(name));
    }
    let common = |w: &str| COMMON.contains(&w) || ordinary(w) || STATUS.contains(&w) || THINGS.contains(&w) || AROUND.contains(&w);
    if common(&low) || common(stem) || common(low.trim_end_matches('s')) {
        return false;
    }
    // `pipewire-0`, `DP-2`, `media-server`: every piece is a common word or a number.
    if low.split('-').all(|w| common(w.trim_end_matches(|c: char| c.is_ascii_digit())) || w.bytes().all(|b| b.is_ascii_digit())) {
        return false;
    }
    let mixed = low.contains('-') || low.contains("<n>") || (stem != low && stem.len() > 2);
    sure || port || mixed
}

/// `l`, from the program `source`, without the names of somebody's own computers.
pub fn cut_servers(l: &str, source: &str) -> String {
    let p = patterns();
    let mut cuts: Vec<(usize, usize)> = Vec::new();
    for c in p.own.captures_iter(l) {
        let Some(m) = c.get(1) else { continue };
        let (before, after) = (&l[..m.start()], &l[m.end()..]);
        let first = m.as_str().split('.').next().unwrap_or("").to_lowercase();
        // `/etc/jail.local`, `jdk.internal.misc`, `_ssh._tcp.local`, `x.home()` are none.
        let inside = before.ends_with(|c: char| c.is_alphanumeric() || "_-.~\\$".contains(c)) || (before.ends_with('/') && !before.ends_with("//"));
        let goes_on = after.starts_with(['(', '_', '-', '=', '<']) || (after.starts_with('.') && after[1..].starts_with(char::is_alphanumeric));
        let known = first.is_empty() || (first == "io" && m.as_str().split('.').count() > 4) || first.starts_with('_') || ["rc", "jail", "fail2ban", "system", "jdk", "sun", "java", "com", "org", "android", "module", "localhost", "this-pc"].contains(&first.as_str()) || m.as_str().to_lowercase().ends_with("docker.internal");
        if !(inside || goes_on || known) {
            cuts.push((m.start(), m.end()));
        }
    }
    // A line about looking a name up.
    let names = l.contains("ame or service") || l.contains("name resolution") || l.contains("no such host") || l.contains("NXDOMAIN");
    let mut look = |re: &Regex, sure: bool| {
        let mut at = 0;
        while let Some(c) = re.captures_at(l, at) {
            let Some(m) = c.get(1) else { break };
            // Look again inside what was found: `resolve host x` holds `host x`.
            at = c.get(0).map_or(m.end(), |all| all.start() + l[all.start()..].chars().next().map_or(1, char::len_utf8));
            let after = &l[m.end()..];
            let trimmed = m.as_str().trim_end_matches(['-', '_']);
            let port = after.strip_prefix(':').is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()) || r.starts_with("<n>"));
            // A pair, a call, a path or a longer word is no computer's name.
            if after.starts_with(['=', '(', '/', '\\', '@', '*']) && !(after.starts_with('/') && l[..m.start()].ends_with("://")) || after.starts_with("::") || trimmed.is_empty() {
                continue;
            }
            // The kernel's own parts have short names in capitals (`failed to connect to HTT`).
            let placeholder = l[..m.start()].ends_with('<') && after.starts_with('>') && ["hex", "id", "addr", "uuid", "time", "path", "mac", "unit"].contains(&trimmed);
            let part = source == "kernel" && trimmed.len() < 6 && trimmed.bytes().all(|b| b.is_ascii_uppercase());
            // `connect to Example daemon`: a program.
            let program = sure && !port && !trimmed.contains(['.', '-']) && ["daemon", "service", "bus", "socket", "session", "process", "agent", "api", "backend"].contains(&word(after.trim_start()).1.as_str());
            // `server holt-nas not responding`, `peer holt-nas at ...`
            let sure = sure || after.starts_with(" not respond") || after.starts_with(" at [");
            if !part && !placeholder && !program && own_server(trimmed, sure, port) {
                let mut end = m.start() + trimmed.len();
                // `connected to 'Holt Server'`: the whole name.
                let quote = l[..m.start()].chars().next_back().filter(|c| OPENING.contains(*c));
                if let Some(z) = quote.filter(|_| after.starts_with(' ')).and_then(|q| quote_closes(&l[end..], q)).filter(|&z| z < 40 && !l[end..end + z].contains([':', '/'])) {
                    end += z;
                }
                // `connect to Holt Family: ...`
                while let Some(r) = l[end..].strip_prefix(' ').filter(|r| trimmed.starts_with(char::is_uppercase) && r.starts_with(char::is_uppercase)) {
                    let (raw, plain) = word(r);
                    let n = raw.trim_end_matches(|c: char| !c.is_alphanumeric()).len();
                    if n == 0 || ordinary(&plain) || COMMON.contains(&plain.as_str()) {
                        break;
                    }
                    end += 1 + n;
                }
                cuts.push((m.start(), end));
            }
        }
    };
    look(&p.after[0], true);
    look(&p.after[1], names);
    look(&p.after[2], true);
    look(&p.after[3], true);
    look(&p.before, true);
    // `Resolving holt-nas (holt-nas)... failed`: the same name anywhere else in the line.
    let again: Vec<(usize, usize)> = cuts.iter().map(|&(a, z)| &l[a..z]).filter(|n| n.chars().count() > 3).collect::<std::collections::BTreeSet<_>>().into_iter().flat_map(|n| l.match_indices(n)).map(|(a, n)| (a, a + n.len())).filter(|&(a, z)| !l[..a].ends_with(char::is_alphanumeric) && !l[z..].starts_with(char::is_alphanumeric)).collect();
    cuts.extend(again);
    cuts.sort_unstable();
    let mut out = String::with_capacity(l.len());
    let mut last = 0;
    for (a, z) in cuts {
        if a >= last {
            out.push_str(&l[last..a]);
            out.push_str(NAME);
        }
        last = last.max(z);
    }
    out.push_str(&l[last..]);
    out
}

/// `Anna Zonneveld (work) <[e-mail removed]>`: whose address it was goes as well.
pub fn cut_mail_names(l: &str) -> String {
    let mut out = String::with_capacity(l.len());
    let mut last = 0;
    for m in patterns().mail.find_iter(l) {
        let head = &l[last..m.start()];
        let bracket = m.as_str().trim_start().starts_with('(');
        let Some((a, z)) = name_at_end(head, bracket) else { continue };
        out.push_str(&head[..a]);
        out.push_str(NAME);
        out.push_str(&head[z..]);
        last = m.start();
    }
    out.push_str(&l[last..]);
    out
}

/// Where the name at the end of `head` stands. `strict`: only words with a capital are one.
fn name_at_end(head: &str, strict: bool) -> Option<(usize, usize)> {
    // `"Zonneveld, Anna" <...>`: all between the quotes.
    let last = head.chars().next_back()?;
    let opening = match last {
        '"' | '\'' => &[last][..],
        '\u{201d}' | '\u{201c}' => &['\u{201c}', '\u{201e}', '\u{201d}'],
        '\u{2019}' => &['\u{2018}', '\u{201a}'],
        '\u{bb}' => &['\u{ab}'],
        _ => &[],
    };
    if !opening.is_empty() {
        let inner = &head[..head.len() - last.len_utf8()];
        let from = inner.char_indices().rev().find(|(_, c)| opening.contains(c)).map(|(i, c)| i + c.len_utf8())?;
        return (!inner[from..].trim().is_empty() && !inner[from..].contains("removed]")).then_some((from, inner.len()));
    }
    // A remark in brackets belongs to it.
    let end = if head.ends_with(')') { head.rfind('(').map_or(head.len(), |i| head[..i].trim_end().len()) } else { head.len() };
    let mut start = end;
    for _ in 0..6 {
        let before = head[..start].trim_end_matches(' ');
        let from = before.rfind(' ').map_or(0, |i| i + 1);
        let w = &before[from..];
        let plain = word(w).1;
        const PARTS: &[&str] = &["van", "von", "de", "der", "den", "la", "le", "di", "da", "du", "del", "ten", "ter", "el", "al", "bin", "y", "e", "zu", "'t"];
        const LEADS: &[&str] = &["to", "from", "by", "for", "of", "and", "or", "sender", "recipient", "author", "committer", "uid", "key", "mail", "email", "e-mail", "reply-to", "cc", "bcc", "signed", "user", "contact", "maintainer", "packager", "address", "is", "was", "the", "with", "account", "identity", "at", "on", "in", "as", "message"];
        let small = !w.starts_with(char::is_uppercase) && !PARTS.contains(&plain.as_str());
        // `mail to anna (...)`: what stands before says that it is a name.
        let told = before[..from].trim_end().rsplit(' ').next().is_some_and(|b| LEADS.contains(&word(b).1.as_str()));
        // The sentence before it ends with such a word or sign.
        if w.is_empty() || w.contains("removed]") || w.ends_with([':', ',', ';', '=', ']', '>']) || LEADS.contains(&plain.as_str()) || (small && ((strict && !told) || AROUND.contains(&plain.as_str()) || ordinary(&plain))) {
            break;
        }
        // `author=Anna`, `"Anna`: the name starts inside the word.
        let opens = |i: usize, c: char| "=\"([<`\u{201c}\u{201e}\u{ab}".contains(c) || (c == '\'' && !w[..i].ends_with(char::is_alphanumeric));
        let inside = w.char_indices().rev().find(|&(i, c)| opens(i, c)).map(|(i, c)| i + c.len_utf8());
        start = from + inside.unwrap_or(0);
        if inside.is_some() {
            break;
        }
    }
    (start < end && head[start..end].contains(char::is_alphabetic)).then_some((start, if start < end { head.len() } else { end }))
}
