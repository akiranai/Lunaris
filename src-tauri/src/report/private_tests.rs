use super::*;
use crate::report::scrub::{caught, claude_line, mark_replacements, people, scrub, scrub_for_claude, scrub_line_for_claude, ScrubCtx};
use crate::report::{names::{cut_mail_names, cut_servers}, spoken::carried, tidy::pieces};
use std::path::Path;

fn maren() -> ScrubCtx {
    ScrubCtx::new(Path::new("/home/maren"), &["maren"], &["lumen-desk"])
}

/// Each pair: a line, and exactly what is left of it.
fn becomes(pairs: &[(&str, &str)]) {
    let bad: Vec<String> = pairs.iter().filter(|(l, want)| cut_line(l, "") != *want).map(|(l, want)| format!("{l}\n  want {want}\n  got  {}", cut_line(l, ""))).collect();
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

#[test]
fn harmless_lines_stay_as_they_are_in_the_question_and_the_report() {
    let lines = [
        "password check failed",
        "token bucket filter loaded",
        "pin 12 of GPIO 4 is already requested",
        "auth: success",
        "secret service started",
        "auth: failed to reach the server",
        "Auth: sddm-helper exited with 1",
        "Authentication error: SDDM::Auth::ERROR_INTERNAL \"Process crashed\"",
        "pam_unix(sudo:auth): authentication failure",
        "pam_unix(gdm-password:auth): conversation failed",
        "pam_unix(passwd:chauthtok): password changed for root",
        "sudo: a password is required",
        "Failed to query password: Timer expired",
        "Failed to read password: No such file or directory",
        "Failed to set up credentials: Protocol error",
        "Access denied for user 'root'@'localhost' (using password: YES)",
        "password: incorrect",
        "the password is wrong",
        "the password is empty",
        "the password is too short",
        "your password is about to expire",
        "Enter the password for root: ",
        "password for root: Timer expired",
        "Password for user root is not set",
        "Failed password for root from host port 22 ssh2",
        "DB_PASSWORD is not set, DB_PASSWORD missing",
        "environment variable API_TOKEN not found",
        "the <token> was <n> and <hex>",
        "token: expired, asking for a new one",
        "SyntaxError: Unexpected token '<' in JSON at position 0",
        "Unexpected token: punc (;)",
        "Failed password for root from host port",
        "token=<hex> auth=<n> password=<n>",
        "password: ******** accepted",
        "password=\"\" is empty",
        "gpio pin: 12",
        "render_pass = 0x55ab12 subpass: 3",
        "bypass=1 compass=north spin: fast",
        "all tests pass: ok",
        "used tokens: 15000",
        "Bearer activated, bearer authentication started",
        "tpm_tis: 2.0 TPM (device-id 0x1B, rev-id 22)",
        "docker run -u 1000:1000 image",
        "systemctl --user status example.service: failed",
        "journalctl -u example.service -p 3",
        "mkdir -p x failed, ssh -p 22 box",
        "option --password is no longer used",
        "unknown option --password-file",
        "connection refused, network is unreachable",
        "device sda2: checksum error (path: usr/bin)",
        "error:/usr is read-only",
        "unix:/run/example is gone",
        "exe:/usr/bin and // a remark",
        "std::vector<int> a:b c//d",
        "NetworkManager state is now CONNECTED_SITE",
        "wlp3s0: Connection to the network failed",
        "wlo1: network is down, connection timed out",
        "device (wlo1): state change: prepare -> config (reason 'none', managed-type: 'full')",
        "wl_display#1: error 0: invalid object 'x'",
        "cookies are enabled",
        "private keys are not kept",
        "drm: pass 2 of 3",
    ];
    let c = maren();
    let bad: Vec<String> = lines.iter().flat_map(|l| [(l, scrub_for_claude(l, &c)), (l, scrub(l, &c))]).filter(|(l, s)| *s != **l).map(|(l, s)| format!("{l}\n  got {s}")).collect();
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

#[test]
fn only_the_value_after_a_secret_word_goes() {
    becomes(&[
        ("password=hunter2 rejected by server", "password=[removed] rejected by server"),
        (r#"{"user":"x","password": "x y","n":1}"#, r#"{"user":"x","password": "[removed]","n":1}"#),
        (r#"{\"password\":\"hunter2\",\"n\":1}"#, r#"{\"password\":\"[removed]\",\"n\":1}"#),
        ("'psk': <'my long pass'>, 'x': <1>", "'psk': <'[removed]'>, 'x': <1>"),
        ("password: Some(\"hun ter2\") }", "password: [removed] }"),
        ("GET /login?user=x&password=hunter2&next=home 401", "GET /login?user=x&password=[removed]&next=home 401"),
        ("mount -o user=x,password=hunter2,vers=3 x", "mount -o user=x,password=[removed],vers=3 x"),
        ("-o \"user=x,password=hunter2\" failed", "-o \"user=x,password=[removed]\" failed"),
        ("PGPASSWORD=x9y psql -h db", "PGPASSWORD=[removed] psql -h db"),
        ("Environment=\"DB_PASS=x y z\" \"A=b\"", "Environment=\"DB_PASS=[removed]\" \"A=b\""),
        ("Authorization: Bearer abc.def and more", "Authorization: [removed]"),
        ("curl -H 'Authorization: Bearer abc' https://example.org", "curl -H 'Authorization: [removed]' https://example.org"),
        ("Set-Cookie: a=1; b=2; Path=/", "Set-Cookie: [removed]"),
        ("X-Api-Key: abc123 sent", "X-Api-Key: [removed] sent"),
        ("private key: MIIEabc", "private key: [removed]"),
        ("aws_secret_access_key = abcDEF", "aws_secret_access_key = [removed]"),
        ("auth=hunter2 ok", "auth=[removed] ok"),
        ("PIN: 4711", "PIN: [removed]"),
        ("tool --password hunter2 --verbose", "tool --password [removed] --verbose"),
        ("tool --db-password='x y' -v", "tool --db-password='[removed]' -v"),
        ("curl -u anna:hunter2 https://example.org", "curl -u [removed] https://example.org"),
        ("curl --user=anna:hunter2 x", "curl --user=[removed] x"),
        ("curl -uanna:hunter2 x", "curl -u[removed] x"),
        ("mysql -h db -phunter2 films", "mysql -h db -p[removed] films"),
        ("sshpass -p hunter2 ssh box", "sshpass -p [removed] ssh box"),
        ("smbclient -U anna%hunter2 x", "smbclient -U anna%[removed] x"),
        ("nmcli dev wifi connect x password hunter2", "nmcli dev wifi connect [name removed] password [removed]"),
        ("the password was hunter2", "the password was [removed]"),
        ("the password is rosebud", "the password is [removed]"),
        ("password for tove: rosebud and tulips", "password for tove: [removed]"),
        ("Password for user tove is rosebud, sorry", "Password for user tove is [removed]"),
        ("passphrase for network 'Holt Net' = rosebud", "passphrase for network 'Holt Net' = [removed]"),
        ("set DB_PASSWORD hunter2 for the service", "set DB_PASSWORD [removed] for the service"),
        ("<user>x</user><password>rose bud</password>", "<user>x</user><password>[removed]</password>"),
        ("OTP code: 482913", "OTP code: [removed]"),
        ("your verification code: 482913", "your verification code: [removed]"),
    ]);
}

#[test]
fn a_command_keeps_its_program_and_loses_its_arguments() {
    becomes(&[
        ("maren : TTY=pts/1 ; PWD=/data/Acme Corp ; USER=root ; COMMAND=/usr/bin/curl -u a:b https://example.org", "user : TTY=pts/1 ; PWD=[path removed] ; USER=root ; COMMAND=/usr/bin/curl [arguments removed]"),
        ("tove : 3 incorrect password attempts ; TTY=pts/1 ; PWD=/ ; USER=root ; COMMAND=/usr/bin/true", "user : 3 incorrect password attempts ; TTY=pts/1 ; PWD=[path removed] ; USER=root ; COMMAND=/usr/bin/true"),
        ("tove : TTY=pts/1 ; PWD=/ ; USER=root ; ENV=A=b C=d ; COMMAND=sudoedit /etc/x", "user : TTY=pts/1 ; PWD=[path removed] ; USER=root ; ENV=[removed] ; COMMAND=sudoedit [arguments removed]"),
        ("tove : (command continued) more of it", "user : (command continued) [arguments removed]"),
        ("tove ran command curl -x y as root from /home/tove", "tove ran command curl [arguments removed] as root from [path removed]"),
        ("command not permitted for tove: curl -x y", "command not permitted for tove: curl [arguments removed]"),
        ("tove: Executing command [USER=root] [TTY=unknown] [CWD=/srv/My Work] [COMMAND=/usr/bin/cp a [b] c]", "tove: Executing command [USER=root] [TTY=unknown] [CWD=[path removed]] [COMMAND=/usr/bin/cp [arguments removed]]"),
        ("for unix-process:42:99 [/bin/bash /srv/x [1].sh] (owned by unix-user:root)", "for unix-process:42:99 [/bin/bash [arguments removed]] (owned by unix-user:root)"),
        ("(root) CMD (/usr/local/bin/backup --to nas)", "(root) CMD (/usr/local/bin/backup [arguments removed])"),
        ("Started [systemd-run] /usr/bin/x --y z.", "Started [systemd-run] /usr/bin/x [arguments removed]"),
        (r#"argc=3 a0="curl" a1="-u" a2="a:b""#, r#"argc=3 a0="curl" [arguments removed]"#),
    ]);
    // The program's name also outlives the rule that shortens paths.
    let s = scrub_line_for_claude("sudo", "maren : TTY=pts/1 ; PWD=/home/maren ; USER=root ; COMMAND=/usr/bin/curl -u a:b x", &maren());
    assert_eq!(s, "user : TTY=pts/1 ; PWD=[path removed] ; USER=root ; COMMAND=/usr/bin/curl [arguments removed]");
}

#[test]
fn network_names_go_and_the_reason_stays() {
    becomes(&[
        ("device (wlo1): Activation: failed for connection 'HoltNet 5G'", "device (wlo1): Activation: failed for connection '[name removed]'"),
        ("wlo1: SSID \"Holt \\\"5G\\\" Net\" auth_failures=1", "wlo1: SSID '[name removed]' auth_failures=1"),
        ("device (wlo1): connection 'Maren's Net' (reason 'none')", "device (wlo1): connection '[name removed]' (reason 'none')"),
        ("wlan0: associate with HoltNet failed", "wlan0: associate with [name removed] failed"),
        ("wlan0: Connected to Holt Family 5G", "wlan0: Connected to [name removed]"),
        ("/net/connman/service/wifi_001122334455_486f6c74_managed_psk", "/net/connman/service/wifi_[name removed]_managed_psk"),
        ("Error loading /var/lib/iwd/Holt Net.psk", "Error loading /var/lib/iwd/[name removed].psk"),
    ]);
    // The source tells what the line does not.
    assert_eq!(cut_line("Connected to HoltNet", "iwd"), "Connected to [name removed]");
    assert_eq!(cut_line("Connected to HoltNet", "example-app"), "Connected to HoltNet");
    assert_eq!(cut_line("Started 'Daily Cleanup' timer", "systemd"), "Started 'Daily Cleanup' timer");
    // What the program says about itself stays.
    for l in ["dhcp-init: Using DHCP client 'internal'", "monitoring kernel firmware directory '/usr/lib/firmware'."] {
        assert_eq!(cut_line(l, "NetworkManager"), l);
    }
}

#[test]
fn a_path_inside_a_drive_keeps_only_a_system_folder() {
    becomes(&[
        ("root 5, links 1 (path: maren/Documents/Tax 2026.pdf)", "root 5, links 1 (path: [path removed])"),
        ("links 1 (path: Photos/Anna (1) b.jpg)", "links 1 (path: [path removed])"),
        ("links 1 (path: var/lib/flatpak/app/org.example.App/x)", "links 1 (path: var/lib/flatpak/…)"),
        ("links 1 (path: usr/lib/libexample.so)", "links 1 (path: usr/lib/…)"),
        ("links 1 (path: etc/holt/secret plan)", "links 1 (path: etc/…)"),
        ("links 1 (path: @/var/log/x.log)", "links 1 (path: @/var/log/…)"),
        ("links 1 (path: @home/maren/x y)", "links 1 (path: [path removed])"),
        ("links 1 (path: never closed/a b", "links 1 (path: [path removed]"),
    ]);
}

#[test]
fn shares_and_bluetooth_addresses_go() {
    becomes(&[
        ("mount error(13): cannot mount //nas/films on /mnt/nas", "mount error(13): cannot mount [share removed] on /mnt/nas"),
        ("mount.nfs: no answer from nas:/export/x on /mnt/nas", "mount.nfs: no answer from [share removed] on /mnt/nas"),
        ("open smb://nas/films: refused", "open [share removed]: refused"),
        (r"CIFS: VFS: \\nas\Family Photos error -13", "CIFS: VFS: [share removed] error -13"),
        ("nfs: server nas not responding, timed out", "nfs: server [name removed] not responding, timed out"),
        ("/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF/sep1", "/org/bluez/hci0/dev_[address removed]/sep1"),
        ("from AA_BB_CC_DD_EE_FF 11_22_33_44_55_66 on", "from [address removed] [address removed] on"),
        ("snd_hda_01_02_03 a_b_c_d_e_f", "snd_hda_01_02_03 a_b_c_d_e_f"),
    ]);
}

#[test]
fn file_names_with_spaces_keep_no_tail() {
    let c = maren();
    for (l, want) in [
        ("Cannot open /run/media/x/USB/taxes 2025.pdf: Input/output error", "Cannot open /run/media/…: Input/output error"),
        ("open /mnt/data/x/y: Permission denied", "open /mnt/data/… Permission denied"),
        ("open '/mnt/Tove's Disk/x/y.pdf' failed", "open '/mnt/[folder]/…' failed"),
        (r#""Option \"Device\" \"/dev/input/event5\"\n""#, r#""Option \"Device\" \"/dev/input/…"\n""#),
        (r"open \'/mnt/Tove's Disk/x/y.pdf\' failed", r"open \'/mnt/[folder]/…' failed"),
        ("/usr/lib/example/tool started Example.app", "/usr/lib/… started Example.app"),
        ("Cannot open /home/maren/diary.txt: Input/output error", "Cannot open ~/…"),
        (r"load C:\windows\system32\d3d11.dll", r"load C:\windows\system32\d3d11.dll"),
        (r"load Z:\srv\work\Acme\offer 3.docx now", r"load Z:\srv\work\… now"),
    ] {
        assert_eq!(scrub_for_claude(l, &c), want, "{l}");
    }
}

#[test]
fn odd_lines_never_panic_and_cleaning_twice_changes_nothing_more() {
    let odd = ["password=", "password: ", "\"password\":\"", "--password", "-u ", "-u :", "COMMAND=", "COMMAND= x", "(path: ", "(path: )", "//", "\\\\", "\\\\é\\ü", "ssid=", "ssid=\"", "'", "\"\"\"", "token=é", "psk='é", "é_AA_BB_CC_DD_EE_FF_é", "connection '", "PWD=/", "ENV= ; ", "cookie=a; b", "auth: \\", "pass=(((", "secret=\\\"", "network  é", "smb://", "x:/", "C:\\é\\é\\é é.pdf"];
    for l in odd {
        for source in ["", "NetworkManager", "sudo"] {
            let once = cut_line(l, source);
            assert_eq!(cut_line(&once, source), once, "{l:?}");
        }
    }
    for l in ["password=hunter2 rejected", "Authorization: Bearer abc", "maren : TTY=pts/1 ; PWD=/x ; USER=root ; COMMAND=/usr/bin/curl x", "device (wlo1): connection 'A b'", "links 1 (path: a/b)", "links 1 (path: var/lib/flatpak/x)", "mount //nas/films x"] {
        let once = scrub_for_claude(l, &maren());
        assert_eq!(scrub_for_claude(&once, &maren()), once, "{l:?}");
    }
}

#[test]
fn everything_put_in_is_marked_in_the_preview() {
    let c = maren();
    for l in ["password=hunter2 for maren", "maren : TTY=pts/1 ; PWD=/srv/x ; USER=root ; COMMAND=/usr/bin/curl -u a:b", "wlo1: SSID \"Holt Net\" failed", "links 1 (path: a/b c)", "mount //nas/films x", "dev_AA_BB_CC_DD_EE_FF failed", "key ghp_exampleToken0123456789abcd refused"] {
        let s = scrub_for_claude(l, &c);
        let segs = mark_replacements(l, &s);
        assert_eq!(segs.iter().map(|g| g.text.as_str()).collect::<String>(), s);
        let plain: String = segs.iter().filter(|g| !g.marked).map(|g| g.text.as_str()).collect();
        assert!(s.contains("removed]") && !plain.contains("removed"), "{l:?}: {segs:?}");
    }
}

#[test]
fn the_other_people_with_an_account_are_known_too() {
    let text = "root:x:0:0:root:/root:/bin/bash\ndaemon:x:2:2::/:/usr/bin/nologin\nmaren:x:1000:1000:Maren Holt,,,:/home/maren:/bin/zsh\nanna92:x:1001:1001::/home/anna92:/bin/bash\nsync-tool:x:59999:9::/:/bin/sh\ndyn:x:61184:61184:Made up:/:/bin/sh\nnobody:x:65534:65534:Nobody:/:/usr/bin/nologin\nbroken line\n:x:1002:1::/:\n";
    let names: Vec<(String, String)> = people(text);
    let short: Vec<(&str, &str)> = names.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    assert_eq!(short, [("maren", "Maren Holt,,,"), ("anna92", ""), ("sync-tool", "")]);
}

#[test]
fn a_very_long_line_takes_no_long_time() {
    let c = maren();
    for part in ["password=", "password: a b ", "'", "\"a\" ", "ssid=x ", "connection 'a' ", "//nas/x ", "/mnt/a/b c ", "C:\\users\\x\\y z ", "(path: a ", "[", "AA_BB_CC_DD_EE_", "-u a:b ", "x", "COMMAND=a ", ", ", "&", "password is ", "password word ", "the password ", "a.pdf ", "Word ", "Word b/c.pdf ", "'a', ", "\"--password\" ", "\u{1b}[31m", "\u{1b}]0;a", "[31m", "\\n", "password:\n", "\n", "a\u{200b}b ", "u@h:x ", "login a:b ", "x as password ", "SSID a ", "invalid user a ", "passwd input=", "a - ", "\u{8}"] {
        // Short enough to say the same on a busy computer: work that grows out of hand would still take minutes.
        let line = part.repeat(8_000 / part.len());
        let t = std::time::Instant::now();
        scrub_line_for_claude("NetworkManager", &line, &c);
        assert!(t.elapsed().as_secs() < 10, "{part:?} took {:?}", t.elapsed());
    }
}

/// Pieces the rules look for, in any order and next to any other: whatever the text, nothing stops working.
#[test]
fn no_mix_of_pieces_makes_the_scrubber_fail() {
    const PIECES: &[&str] = &[
        "password", "=", ": ", " ", "\"", "'", "\\\"", "[", "]", "(", ")", "\u{fc}ber", "\u{1f642}", "\n", "\\n", "\u{1b}[31m", "\u{0}", "\u{8}", "\u{200b}", "is", "set to", "from", "to", "user", "invalid user ", "FAILED LOGIN ", "FOR ", "192.0.2.7", "x@y", ":/", "//nas/", "\\\\nas\\", "a.pdf", "\u{e9}.odt", "/home/maren/", "~/", "SSID ", "access point: ",
        "connection ", "--password ", "-p", "-u ", ", ", "', '", "Bearer ", "\u{201c}", "\u{2019}", "COMMAND=", "maren", "<n>", "removed]", "\u{5bc6}\u{7801}\u{ff1a}", "echo ", " | passwd", "error: '", "%3D", "C:\\", "\u{2026}", "=>", "as password", "login ", "{", "}", "<a key=\"password\">", "</a>", "\u{130}", "\u{1e9e}",
    ];
    let c = ScrubCtx::new(Path::new("/home/maren"), &["maren", "anna92"], &["lumen-desk"]);
    let mut x: u64 = 0x2545_F491_4F6C_DD1D;
    for i in 0..4000 {
        let mut line = String::new();
        for _ in 0..(2 + i % 12) {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            line.push_str(PIECES[(x % PIECES.len() as u64) as usize]);
        }
        let source = ["NetworkManager", "example-app", "bluetoothd"][i % 3];
        let ok = std::panic::catch_unwind(|| {
            let m = crate::report::scrub::message_for_claude(source, &line, &c);
            crate::report::scrub::mark_replacements(&m.before, &m.after);
            crate::report::scrub::message_to_explain(&line, &c);
            crate::report::scrub::scrub_pattern_for_claude(source, &line, &c);
        });
        assert!(ok.is_ok(), "{line:?}");
    }
}

// ---- fix round 1 ----

/// What the question shows for a whole message from `source`, and what "Explain this" shows: both must hold to it.
fn sent(source: &str, raw: &str) -> String {
    crate::report::scrub::message_for_claude(source, raw, &maren()).after
}

#[test]
fn a_line_break_or_tab_splits_words_and_never_joins_them() {
    let c = ScrubCtx::new(Path::new("/home/maren"), &["maren"], &["lumen-desk"]);
    for sep in ["\n", "\r\n", "\r", "\t", "\u{b}", "\u{c}", "\u{85}", "\u{2028}", "\u{2029}", "\u{a0}", "\u{3000}", "\u{0}", "\u{1e}", "\u{1f}"] {
        for (raw, want) in [
            ("Failed to open|/home/maren/Documents/Ontslag Petra.odt", "Failed to open ~/Documents/…"),
            ("login|maren|failed", "login user failed"),
            ("on|lumen-desk|now", "on this-pc now"),
            ("from|192.168.1.20|port", "from [address removed] port"),
            ("link|aa:bb:cc:dd:ee:ff|up", "link [address removed] up"),
            ("mount|//nas/films|failed", "mount [share removed] failed"),
            ("password:|hunter2", "password: [removed]"),
            ("tool --password|hunter2", "tool --password [removed]"),
        ] {
            let raw = raw.replace('|', sep);
            let got = crate::report::scrub::message_for_claude("example-app", &raw, &c);
            assert_eq!(got.after, want, "{raw:?}");
            assert_eq!(crate::report::scrub::message_to_explain(&raw, &c), want, "{raw:?}");
        }
    }
    // Only the line with the home path loses its end; the lines after it stay.
    assert_eq!(sent("systemd-coredump", "Cannot read /home/maren/x/y z.txt\nSignal: 11 (SEGV)\nStack trace of thread 42"), "Cannot read ~/x/… Signal: 11 (SEGV) Stack trace of thread 42");
    // Breaks written as text are breaks too, and stay as they were written.
    assert_eq!(sent("example-app", r"login\nmaren\nfailed at\n/home/maren/Documents/x y.odt"), r"login\nuser\nfailed at\n~/Documents/…");
    assert_eq!(sent("example-app", "login#012maren#012failed"), "login#012user#012failed");
    assert_eq!(sent("wine", r"open C:\users\nina\new things\x.txt now"), r"open C:\users\user\… now");
    // What a command got on its next lines goes with its other arguments.
    assert_eq!(sent("sudo", "maren : TTY=pts/1 ; PWD=/ ; USER=root ; COMMAND=/usr/bin/sh -c a#012echo Zonneveld"), "user : TTY=pts/1 ; PWD=[path removed] ; USER=root ; COMMAND=/usr/bin/sh [arguments removed]");
}

#[test]
fn invisible_characters_and_colours_hide_nothing() {
    for (raw, want) in [
        ("\u{1b}[31mmaren\u{1b}[0m failed", "user failed"),
        ("password\u{1b}[0m=\u{1b}[36mhunter2\u{1b}[0m", "password=[removed]"),
        ("login\u{1b}[1;31mmaren\u{1b}[0mfailed", "login user failed"),
        ("hello ma\u{200b}ren and mar\u{7}en", "hello user and user"),
        ("login\u{7}maren", "login user"),
        ("pass\u{7}word=hunter2", "password=[removed]"),
        ("m\u{8}ma\u{8}ar\u{8}re\u{8}en\u{8}n here", "user here"),
        ("\u{1b}]0;maren@lumen-desk: ~/Zonneveld\u{7}ready", "ready"),
        ("\u{1b}]8;;file:///home/maren/Zonneveld.pdf\u{1b}\\link\u{1b}]8;;\u{1b}\\ ok", "link ok"),
        ("\u{9b}31mmaren\u{9b}0m failed", "user failed"),
        ("\u{1b}[2K\u{1b}[1Gmaren\u{1b}[5Cfailed", "user failed"),
        // The escape character was lost or written as text on its way into the log.
        ("[31mmaren[0m failed", "user failed"),
        ("password[0m=[36mhunter2[0m", "password=[removed]"),
        (r"\x1b[31mmaren\x1b[0m failed", "user failed"),
        (r"\033[1mmaren\033[m failed", "user failed"),
        ("#033[31mmaren#033[0m failed", "user failed"),
        ("^[[31mmaren^[[0m failed", "user failed"),
        // Brackets that are no colour stay.
        ("took [10ms] and [5m] on [1/2]", "took [10ms] and [5m] on [1/2]"),
    ] {
        assert_eq!(sent("example-app", raw).trim(), want, "{raw:?}");
    }
    let m = crate::report::scrub::message_for_claude("x", "ma\u{200b}ren", &maren());
    assert!(m.hidden && !crate::report::scrub::message_for_claude("x", "\u{1b}[31mred\u{1b}[0m\nline", &maren()).hidden);
}

#[test]
fn a_command_written_as_a_list_loses_its_secrets() {
    becomes(&[
        ("run ['sshpass', '-p', 'hunter2', 'ssh', 'box']", "run ['sshpass', '-p', '[removed]', 'ssh', 'box']"),
        ("run ['tool', '--password', 'hunter2']", "run ['tool', '--password', '[removed]']"),
        ("run ['curl', '-u', 'petra:hunter2', 'https://example.org']", "run ['curl', '-u', '[removed]', 'https://example.org']"),
        ("run ['mysql', '-h', 'db', '-phunter2']", "run ['mysql', '-h', 'db', '-p[removed]']"),
        ("args: '-phunter2', 'films'", "args: '-p[removed]', 'films'"),
        (r#"exec ["tool","--password","hunter2"]"#, r#"exec ["tool","--password","[removed]"]"#),
        (r#"exec [\"tool\",\"--db-password\",\"rose bud\"]"#, r#"exec [\"tool\",\"--db-password\",\"[removed]\"]"#),
        (r#"spawn "sshpass" "-p" "rosebud" "ssh""#, r#"spawn "sshpass" "-p" "[removed]" "ssh""#),
        ("('docker', 'login', '-u', 'petra', '-p', 'rosebud')", "('docker', 'login', '-u', '[name removed]', '-p', '[removed]')"),
        (r#"setenv("DB_PASSWORD", "rosebud")"#, r#"setenv("DB_PASSWORD", "[removed]")"#),
        ("[b'tool', b'--token', b'rosebud']", "[b'tool', b'--token', b'[removed]']"),
        ("['redis-cli', '-a', 'rosebud', 'ping']", "['redis-cli', '-a', '[removed]', 'ping']"),
        ("run [sshpass -p rosebud ssh box]", "run [sshpass -p [removed] ssh box]"),
        // Lists with nothing secret in them.
        ("run ['mkdir', '-p', '/usr/share/x']", "run ['mkdir', '-p', '/usr/share/x']"),
        ("run ['ssh', '-p', '22', 'box']", "run ['ssh', '-p', '22', 'box']"),
        ("run ['gcc', '-pthread', '-pipe']", "run ['gcc', '-pthread', '-pipe']"),
        (r#"fields ["user", "password", "email"]"#, r#"fields ["user", "password", "email"]"#),
    ]);
}

#[test]
fn a_word_that_reports_something_is_only_harmless_alone() {
    becomes(&[
        ("authorization=Bearer hunter2token", "authorization=[removed]"),
        ("authorization=Basic cm9zZWJ1ZA== sent", "authorization=[removed] sent"),
        ("auth: Digest rosebud and", "auth: [removed] and"),
        ("proxy-authorization: Token rosebud", "proxy-authorization: [removed]"),
        ("token=Bearer rosebud next", "token=[removed] next"),
        ("psk=no more secrets 9", "psk=[removed]"),
        ("password=true love waits 77", "password=[removed]"),
        ("passphrase: wrong side of town", "passphrase: [removed]"),
        ("password: invalid as a three dollar bill", "password: [removed]"),
        ("password=none, user=x", "password=none, user=x"),
        ("password: wrong", "password: wrong"),
        ("password: incorrect (3 tries left)", "password: incorrect (3 tries left)"),
        ("password=false", "password=false"),
    ]);
}

#[test]
fn a_password_told_in_a_sentence_goes() {
    becomes(&[
        ("new password set to rosebud", "new password set to [removed]"),
        ("password changed from rosebud to tulips", "password changed from [removed] to [removed]"),
        ("password for tove was reset to rosebud", "password for tove was reset to [removed]"),
        ("changed root password to rosebud", "changed root password to [removed]"),
        ("setting password to 'rose bud' now", "setting password to '[removed]' now"),
        ("password (attempt 2): rosebud", "password (attempt 2): [removed]"),
        ("password [2/3]: rosebud", "password [2/3]: [removed]"),
        ("password attempt 2: rosebud", "password attempt 2: [removed]"),
        ("password entered: rosebud", "password entered: [removed]"),
        ("Password again: rosebud", "Password again: [removed]"),
        ("the password is correct horse battery staple", "the password is [removed]"),
        ("the password is rosebud and tulips", "the password is [removed]"),
        ("wachtwoord is rosebud", "wachtwoord is [removed]"),
        ("het wachtwoord: rosebud", "het wachtwoord: [removed]"),
        ("mot de passe : rosebud", "mot de passe : [removed]"),
        ("Passwort: rosebud", "Passwort: [removed]"),
        ("Passwort ist rosebud", "Passwort ist [removed]"),
        ("contrase\u{f1}a: rosebud", "contrase\u{f1}a: [removed]"),
        ("contrasen\u{303}a es rosebud", "contrasen\u{303}a es [removed]"),
        ("\u{43f}\u{430}\u{440}\u{43e}\u{43b}\u{44c}: rosebud", "\u{43f}\u{430}\u{440}\u{43e}\u{43b}\u{44c}: [removed]"),
        ("\u{5bc6}\u{7801}\u{ff1a}rosebud", "\u{5bc6}\u{7801}\u{ff1a}[removed]"),
        ("pw=rosebud ok", "pw=[removed]"),
        ("bindpw=rosebud", "bindpw=[removed]"),
        ("bindpw rosebud", "bindpw [removed]"),
        ("requirepass rosebud", "requirepass [removed]"),
        ("CREATE USER petra IDENTIFIED BY 'rosebud'", "CREATE USER petra IDENTIFIED BY '[removed]'"),
        ("IDENTIFIED WITH mysql_native_password BY 'rose bud';", "IDENTIFIED WITH mysql_native_password BY '[removed]';"),
        ("SET PASSWORD = PASSWORD('rosebud')", "SET PASSWORD = [removed]"),
        ("docker login -u petra -p rosebud registry", "docker login -u [name removed] -p [removed] registry"),
        ("podman login --username petra --password rosebud", "podman login --username [name removed] --password [removed]"),
        (r#"{"name":"password","value":"rosebud"}"#, r#"{"name":"password","value":"[removed]"}"#),
        (r#"{"value": "rosebud", "key": "api_token"}"#, r#"{"value": "[removed]", "key": "api_token"}"#),
        (r#"<property name="password" value="rosebud"/>"#, r#"<property name="password" value="[removed]"/>"#),
        (r#"<entry key="db.password">rosebud</entry>"#, r#"<entry key="db.password">[removed]</entry>"#),
        ("tried password rosebud twice", "tried password [removed] twice"),
        ("password rosebud was refused", "password [removed] was refused"),
        ("echo rosebud | passwd --stdin tove", "echo [removed] | passwd --stdin tove"),
        ("echo tove:rosebud | sudo chpasswd", "echo [removed] | sudo chpasswd"),
        ("password%3Drosebud%26x", "password%3D[removed]"),
        ("machine example.org login petra password rosebud", "machine example.org login [name removed] password [removed]"),
    ]);
}

#[test]
fn what_was_typed_at_the_name_prompt_goes() {
    becomes(&[
        ("Invalid user rosebud from 192.0.2.7 port 51234", "Invalid user [name removed] from 192.0.2.7 port 51234"),
        ("Failed password for invalid user rosebud from 192.0.2.7 port 5 ssh2", "Failed password for invalid user [name removed] from 192.0.2.7 port 5 ssh2"),
        ("input_userauth_request: invalid user rosebud [preauth]", "input_userauth_request: invalid user [name removed] [preauth]"),
        ("Invalid user rose bud from 192.0.2.7", "Invalid user [name removed] from 192.0.2.7"),
        ("Illegal user rosebud from 192.0.2.7", "Illegal user [name removed] from 192.0.2.7"),
        ("FAILED LOGIN (1) on '/dev/tty1' FOR 'rosebud', Authentication failure", "FAILED LOGIN (1) on '/dev/tty1' FOR '[name removed]', Authentication failure"),
        ("Accepted password for petra from 192.0.2.7 port 4 ssh2", "Accepted password for [name removed] from 192.0.2.7 port 4 ssh2"),
        ("Disconnected from user petra 192.0.2.7 port 4", "Disconnected from user [name removed] 192.0.2.7 port 4"),
        ("Connection closed by authenticating user rosebud 192.0.2.7 port 4 [preauth]", "Connection closed by authenticating user [name removed] 192.0.2.7 port 4 [preauth]"),
        ("New session '3' of user 'petra' with class 'user'.", "New session '3' of user '[name removed]' with class 'user'."),
        ("New session '1' of user 'sddm' with class 'greeter'.", "New session '1' of user 'sddm' with class 'greeter'."),
        ("PAM: User not known to the underlying authentication module for illegal user petra from 192.0.2.7", "PAM: User not known to the underlying authentication module for illegal user [name removed] from 192.0.2.7"),
        ("FAILED LOGIN 1 FROM tty1 FOR rosebud, User not known", "FAILED LOGIN 1 FROM tty1 FOR [name removed], User not known"),
        ("sudo: unknown user: rosebud", "sudo: unknown user: [name removed]"),
        ("sudo: unknown user rosebud", "sudo: unknown user [name removed]"),
        ("check pass; user unknown", "check pass; user unknown"),
        ("user unknown: rosebud", "user unknown: [name removed]"),
        ("user rosebud unknown", "user [name removed] unknown"),
        ("su: user rosebud does not exist", "su: user [name removed] does not exist"),
        ("no such user: 'rosebud'", "no such user: '[name removed]'"),
        ("chown: invalid user: 'rosebud:users'", "chown: invalid user: '[name removed]'"),
        ("User rosebud from 192.0.2.7 not allowed because not listed in AllowUsers", "User [name removed] from 192.0.2.7 not allowed because not listed in AllowUsers"),
        (r#"op=PAM:authentication acct="rosebud" exe="/usr/bin/login""#, r#"op=PAM:authentication acct="[name removed]" exe="/usr/bin/login""#),
        ("unknown user or bad password", "unknown user or bad password"),
        ("invalid user name", "invalid user name"),
        ("user service not found", "user service not found"),
    ]);
}

#[test]
fn an_unquoted_network_name_goes_whole() {
    let s = |source: &str, l: &str| cut_line(l, source);
    for (source, l, want) in [
        ("NetworkManager", "device (wlo1): Activation: (wifi) access point: my little home net (secured)", "device (wlo1): Activation: (wifi) access point: [name removed] (secured)"),
        ("wpa_supplicant", "wlo1: Trying to associate with SSID the promised lan", "wlo1: Trying to associate with SSID [name removed]"),
        ("wpa_supplicant", "wlo1: SSID not found", "wlo1: SSID not found"),
        ("plasmashell", "Failed to activate connection rose garden: timed out", "Failed to activate connection [name removed]: timed out"),
        ("NetworkManager", "no secrets for connection rose garden 5g", "no secrets for connection [name removed]"),
        ("iwd", "Connected to my home wifi", "Connected to [name removed]"),
        ("nm-applet", "joined rose garden after 3 tries", "joined [name removed] after 3 tries"),
        ("example-app", "nmcli connection up rose-garden", "nmcli connection up [name removed]"),
        ("example-app", "WiFi connected to the rose garden (5 GHz)", "WiFi connected to [name removed] (5 GHz)"),
        ("NetworkManager", "device (wlo1): connection is now down", "device (wlo1): connection is now down"),
        // The reason in quotes is no name; one inside it is.
        ("NetworkManager", "failed to connect modem: 'Serial command timed out'", "failed to connect modem: 'Serial command timed out'"),
        ("NetworkManager", "failed to connect modem: 'SIM PIN required'", "failed to connect modem: 'SIM PIN required'"),
        ("NetworkManager", "activation error: 'connection to HoltNet timed out'", "activation error: 'connection to [name removed] timed out'"),
        ("NetworkManager", "failed: 'Holt Garden'", "failed: '[name removed]'"),
        ("NetworkManager", "wifi error \"no such network 'HoltNet'\"", "wifi error \"no such network '[name removed]'\""),
    ] {
        assert_eq!(s(source, l), want, "{l}");
    }
}

#[test]
fn a_document_or_photo_name_goes_without_a_leading_slash_too() {
    becomes(&[
        ("Zonneveld/akte 3.pdf: Failed to copy", "[file name removed]: Failed to copy"),
        ("Printing \"Ontslagbrief Petra.pdf\"", "Printing \"[file name removed]\""),
        ("open ./Zaak/akte.pdf failed", "open [file name removed] failed"),
        ("Copying Acme Corp/offer 3.docx done", "Copying [file name removed] done"),
        ("Printing Ontslagbrief Petra.pdf on laser", "Printing [file name removed] on laser"),
        ("title 'Ontslagbrief Petra.pdf - Viewer' closed", "title '[file name removed]' closed"),
        ("cannot read ../Petra/scan.png: error", "cannot read [file name removed]: error"),
        ("moved to /mnt/Ontslag Petra.pdf now", "moved to /mnt/… now"),
        ("saved \"/tmp/Ontslag Petra.pdf\"", "saved \"/tmp/…\""),
        ("GET https://example.org/Ontslag-Petra.pdf 200", "GET https://example.org/… 200"),
        ("copy sftp:petra@holt-nas:/volume1/backup failed", "copy [share removed] failed"),
        ("copy petra@holt-nas:backup/x failed", "copy [share removed] failed"),
        ("ssh petra@holt-nas failed", "ssh [address removed] failed"),
        ("rsync://holt-nas/films/x: denied", "[share removed]: denied"),
        ("getty@tty1.service: failed, user@1000.service: x", "getty@tty1.service: failed, user@1000.service: x"),
        // Programs, libraries and themes are no documents.
        ("cannot load icons/hicolor/48x48/apps/x.png", "cannot load icons/hicolor/48x48/apps/x.png"),
        ("cannot load /usr/share/icons/x.png and lib/libx.so", "cannot load /usr/share/icons/x.png and lib/libx.so"),
        ("mime application/pdf and *.pdf, src/main.c:12", "mime application/pdf and *.pdf, src/main.c:12"),
    ]);
    let c = maren();
    assert_eq!(scrub_for_claude("open \"/home/maren/Ontslag Petra.odt\" failed", &c), "open \"~/…\" failed");
    assert_eq!(scrub("open \"/home/maren/Ontslag Petra.odt\" failed", &c), "open \"~/…\" failed");
}

#[test]
fn logins_in_addresses_and_other_peoples_folders_go() {
    let c = maren();
    for (l, want) in [
        ("open smb://petra;WORK:hunter2@holt-nas/share failed", "open [share removed] failed"),
        ("db mysql://petra:hun ter2@db/films refused", "db mysql://…@…/films refused"),
        ("get https://petra:hun/ter2@example.org/x", "get https://…@…/x"),
        ("http://127.0.0.1:8080/a@b", "http://[address removed]:8080/a@b"),
        ("mounted at /media/petra/USB1", "mounted at /media/user/…"),
        ("open C:\\Users\\Petra Holt\\Documents\\x.pdf", "open C:\\Users\\user\\…"),
        ("open C:\\users\\steamuser\\AppData\\x", "open C:\\users\\steamuser\\…"),
        ("run C:\\Users\\petra", "run C:\\Users\\user"),
        ("read /home/petra/Documents/x.txt", "read /home/user/…"),
    ] {
        assert_eq!(scrub_for_claude(l, &c), want, "{l}");
    }
    let from = |source: &str, l: &str| crate::report::scrub::message_for_claude(source, l, &c).after;
    for (source, l, want) in [
        ("bluetoothd", "Connected to device Petra Buds", "Connected to device [name removed]"),
        ("kdeconnectd", "Device \"Petras Telefoon\" is reachable", "Device \"[name removed]\" is reachable"),
        ("kdeconnectd", "paired with Petras Telefoon", "paired with [name removed]"),
        ("bluetoothd", "connect to device failed: Host is down (112)", "connect to device failed: Host is down (112)"),
        ("plasmashell", "Network Holt Net disconnected", "Network [name removed] disconnected"),
        ("plasmashell", "Network interface eth0 disconnected", "Network interface eth0 disconnected"),
        ("example-app", "hotspot name: Holt Net", "hotspot name: [name removed]"),
        ("NetworkManager", "failing activation for Holt Net", "failing activation for [name removed]"),
    ] {
        assert_eq!(from(source, l), want, "{l}");
    }
}

#[test]
fn harmless_sentences_with_the_same_words_stay() {
    let c = maren();
    let lines = [
        "password: must be at least 8 characters",
        "Password: prompt shown",
        "Failed to get secret: no backend",
        r#"error getting credentials - err: exec: "docker-credential-pass": executable file not found in $PATH"#,
        "Failed to store secret: no keyring daemon is running",
        "the password is not stored",
        "password is required for this",
        "the password is 8 characters long",
        "password is the same as before",
        "password set to expire in 5 days",
        "password was changed by root",
        "password authentication failed",
        "using password authentication",
        "with password prompt shown",
        "wrong password entered, 2 tries left",
        "incorrect password attempts: 3",
        "password hash mismatch",
        "password check: ok",
        "new password required",
        "token refresh failed: no response",
        "secret collection is locked",
        "pinctrl: pin 12 is busy",
        "pin 4 set to high",
        "tokens per second: 41",
        "unlock the keyring with password file missing",
        "invalid user id",
        "['ls', '-l', '--color']",
        "tar: README.txt: file changed as we read it",
        "loading \"libexample.so.3\" took [10ms]",
        "ssh: connect to port 22: Connection refused",
        "Key type psk registered",
        "Listening on Credential Encryption/Decryption.",
        "nc.go:347: [Info] credentials invalidated, will retry with new creds",
        "image created tag=\"example-dangling@sha256:12ab\"",
        "using random MAC address (scanning)",
        "wrong password - try again",
        "worked at [5m ago] and [12m]",
        "password popup closed",
        "password required for org.example.action",
        "passwd: password unchanged",
        "passwd: all authentication tokens updated successfully",
        "gkr-pam: stashed password to try later in open session",
        "Started Dispatch Password Requests to Console Directory Watch.",
        "Reached target Host and Network Name Lookups.",
        "Starting Network Name Resolution...",
        "master password required",
    ];
    let bad: Vec<String> = lines.iter().flat_map(|l| [(l, scrub_for_claude(l, &c)), (l, scrub(l, &c))]).filter(|(l, s)| *s != **l).map(|(l, s)| format!("{l}\n  got {s}")).collect();
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

#[test]
fn accounts_that_nobody_can_log_in_with_are_no_people() {
    let text = "maren:x:1000:1000:Maren Holt:/home/maren:/bin/zsh\nsteam:x:1001:1001::/var/lib/steam:/usr/bin/nologin\nnixbld1:x:30001:30000:Nix build user 1:/var/empty:/sbin/nologin\nguest:x:1002:1::/:/bin/false\nanna92:x:1003:1::/home/anna92:\n";
    let names: Vec<String> = people(text).into_iter().map(|p| p.0).collect();
    assert_eq!(names, ["maren", "anna92"]);
}

#[test]
fn odd_quotes_and_arrows_next_to_a_keyword_do_not_stop_the_scrubber() {
    let c = maren();
    for (line, left) in [
        ("The secret is “rosebud77”", "The secret is “[removed]”"),
        ("The PIN is “1234”", "The PIN is “[removed]”"),
        ("secret for anna: “abc”", "secret for anna: “[removed]”"),
        ("token→abc", "token→[removed]"),
        ("acct=\"é", "acct=\"[name removed]"),
        ("acct=“é", "acct=[name removed]"),
        ("new user: name=\"é", "new user: name=\"[name removed]"),
        ("Accepted password for [ß from 192.0.2.7 port 4", "Accepted password for [[name removed] from [address removed] port 4"),
    ] {
        assert_eq!(scrub_for_claude(line, &c), left, "{line}");
        assert_eq!(scrub(line, &c), left, "{line}");
    }
    for line in ["Token is “expired”", "Unexpected token is ‘<’", "“letter.pdf\\”.pdf é.pdf", "„letter.pdf\\“ x.pdf", "'b'é'b'", "\\“\\”\\'\\'"] {
        scrub_for_claude(line, &c);
        scrub(line, &c);
    }
}

/// The words the rules look for, each in the shape it is known in.
const KEYWORDS: &[&str] = &[
    "password", "Passwort", "wachtwoord", "mot de passe", "contraseña", "пароль", "密码", "secret", "token", "PIN", "psk", "otp", "credentials", "passphrase", "password is", "password set to", "changed password from", "password for maren:", "password=", "--password", "\"password\":", "password (", "wrong password -", "tried password", "Bearer", "Authorization:", "identified by",
    "requirepass", "acct=", "user", "invalid user", "Failed password for", "new user: name=", "user unknown:", "login failure for", "is not in the sudoers", "COMMAND=", "PWD=", "CMD (", "proctitle=", "a0=\"x\" a1=", "ran command", "(path: ", "file.pdf", "open x.jpg", "title=", "document", "SSID", "ssid=", "wlan0: Connected to", "connection '", "network", "access point:", "device", "Bluetooth: name",
    "smb://", "//nas/x", "\\\\nas\\x", "nas:/x", "x@nas:", "x@nas", "mount", "/home/maren/", "~/", "/mnt/", "/srv/", "/run/media/", "C:\\users\\", "https://", "a.pdf", "serial:", "by-id/", "LABEL=", "address:", "connect to", "resolve host", "host", "<x@y.example>", "echo x | passwd", "Some(\"--token\"), Some(\"", "['-p', '", "-u x:", "curl -u",
    "Could not resolve host:", "no such host", "nas.local", "x: Name or service not known", "lookup x on", "getaddrinfo ENOTFOUND", "@tcp(", "http://nas", "Holt <[e-mail removed]>", "\"Holt\" <[e-mail removed]>", "Holt (x) <[e-mail removed]>", "from x ([e-mail removed])", "/mnt/Holt x/", "mnt-x.mount", "/dev/disk/by-label/x", "(label x)", "volume label \"x\"", "exceeded for x from", "password from x to",
];
/// What has more than one byte, no width, or a meaning of its own.
const ODD: &[&str] = &["“", "”", "‘", "’", "«", "»", "„", "‚", "「", "」", "→", "⇒", "…", "–", "—", "密", "パ", "é", "e\u{301}", "\u{301}", "ß", "İ", "🔑", "👩\u{200d}💻", "\u{a0}", "\u{2028}", "\u{85}", "\u{200b}", "\u{0}", "\u{1b}[", "\"", "'", "`", "\\", "=", ":", "：", ",", ";", "(", ")", "[", "]", "<", ">", "|", "/", ".", " ", "\n"];

/// At every place around every keyword (also inside it, and at both ends) stands one odd character or two. The rules
/// are called without the net that catches a line on which one of them fails.
#[test]
fn no_odd_character_beside_a_keyword_makes_a_rule_fail() {
    const LINES: usize = 200_000;
    let next = |s: &mut u64| {
        *s = s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (*s >> 33) as usize
    };
    let workers = 12;
    let c = maren();
    let c = &c;
    let bad: Vec<String> = std::thread::scope(|scope| {
        let all: Vec<_> = (0..workers).map(|w| scope.spawn(move || {
            let mut seed = 20_261_224 + w as u64;
            let mut bad = Vec::new();
            for n in (w..LINES).step_by(workers) {
                let word = KEYWORDS[n % KEYWORDS.len()];
                let places: Vec<usize> = (0..=word.len()).filter(|&i| word.is_char_boundary(i)).collect();
                let mut l = word.to_string();
                for _ in 0..1 + next(&mut seed) % 2 {
                    let at = [0, word.len(), word.len(), places[next(&mut seed) % places.len()]][next(&mut seed) % 4];
                    let at = if l.is_char_boundary(at) { at } else { l.len() };
                    l.insert_str(at, ODD[next(&mut seed) % ODD.len()]);
                }
                for _ in 0..next(&mut seed) % 4 {
                    l.push_str([" ", "", "x7y", "\"", "”", "a b", ODD[next(&mut seed) % ODD.len()]][next(&mut seed) % 7]);
                }
                let source = ["", "NetworkManager", "bluetoothd"][n % 3];
                let whole = || pieces(&l).0.iter().map(|p| carried("the password is", "the password is", &claude_line(source, &p.readings().0, c), source)).collect::<String>();
                if caught(|| if n % 4 == 0 { whole() } else { cut_servers(&cut_mail_names(&cut_line(&l, source)), source) }).is_none() {
                    bad.push(l);
                }
            }
            bad
        })).collect();
        all.into_iter().flat_map(|t| t.join().unwrap()).collect()
    });
    assert!(bad.is_empty(), "{} lines, such as {:?}", bad.len(), &bad[..bad.len().min(40)]);
}

#[test]
fn a_quoted_sentence_keeps_its_words_and_loses_the_document_name() {
    becomes(&[
        // The quote holds a sentence.
        ("msg=\"cannot open report.pdf: permission denied\"", "msg=\"cannot open [file name removed]: permission denied\""),
        ("msg=\"cannot open Letter to Anna.pdf: permission denied\"", "msg=\"cannot open [file name removed]: permission denied\""),
        ("level=error msg=\"failed to render page 3 of report.pdf: out of memory\" code=5", "level=error msg=\"failed to render page 3 of [file name removed]: out of memory\" code=5"),
        ("reason 'The file report.pdf could not be read'", "reason 'The file [file name removed] could not be read'"),
        ("\"Could not print letter.docx because the printer is offline\"", "\"Could not print [file name removed] because the printer is offline\""),
        ("error=\"open /mnt/usb/Zaak Holt/akte.pdf: no such file or directory\"", "error=\"open /mnt/usb/…: no such file or directory\""),
        ("msg=\"cannot copy Q b.pdf to C d.odt: disk full\"", "msg=\"cannot copy [file name removed] to [file name removed]: disk full\""),
        ("“okular: cannot open report.pdf: permission denied”", "“okular: cannot open [file name removed]: permission denied”"),
        ("msg=\"cannot open \\\"Anna's letter.pdf\\\": permission denied\"", "msg=\"cannot open \\\"[file name removed]\\\": permission denied\""),
        ("error 'cannot open “report.pdf”'", "error 'cannot open “[file name removed]”'"),
        ("\"Failed to open report.pdf\"", "\"Failed to open [file name removed]\""),
        ("\"Error: notes for Anna.txt could not be saved\"", "\"Error: notes for [file name removed] could not be saved\""),
        // The quote holds a name, perhaps with a program's name behind it.
        ("Printing \"Letter to Anna.pdf\"", "Printing \"[file name removed]\""),
        ("window \"Letter to Anna.pdf - Viewer\" closed", "window \"[file name removed]\" closed"),
        ("window \"Letter to Anna.pdf — Okular\" closed", "window \"[file name removed]\" closed"),
        ("window \"Letter.odt (read-only)\" closed", "window \"[file name removed]\" closed"),
        ("Could not open 'Why Anna left.pdf'", "Could not open '[file name removed]'"),
        ("play « Holt feest.mp4 »", "play «[file name removed]»"),
        ("\"Holt feest.mp4 met Anna\"", "\"[file name removed]\""),
        ("'/srv/games/Zaak Holt/akte.pdf'", "'/srv/games/…'"),
    ]);
}

/// Each line, as the question shows it, and the same line in the report unless `question_only`.
fn shown_as(source: &str, pairs: &[(&str, &str)], question_only: bool) {
    let c = maren();
    let mut bad: Vec<String> = pairs.iter().map(|(l, want)| (l, want, scrub_line_for_claude(source, l, &c))).filter(|(_, want, got)| got != *want).map(|(l, want, got)| format!("{l}\n  want {want}\n  got  {got}")).collect();
    if !question_only {
        bad.extend(pairs.iter().map(|(l, want)| (l, want, scrub(l, &c))).filter(|(_, want, got)| got != *want).map(|(l, want, got)| format!("(report) {l}\n  want {want}\n  got  {got}")));
    }
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

#[test]
fn the_name_of_an_own_computer_goes_from_a_plain_sentence() {
    shown_as("app", &[
        ("ssh: connect to host holtnas port 22: Connection refused", "ssh: connect to host [name removed] port 22: Connection refused"),
        ("ssh: Could not resolve hostname holt-nas: Name or service not known", "ssh: Could not resolve hostname [name removed]: Name or service not known"),
        ("curl: (6) Could not resolve host: holtnas", "curl: (6) Could not resolve host: [name removed]"),
        ("curl: (6) Could not resolve host: api.holtfamily.example", "curl: (6) Could not resolve host: [name removed]"),
        ("curl: (7) Failed to connect to holt-nas.fritz.box port 8080 after 3 ms: Could not connect to server", "curl: (7) Failed to connect to [name removed] port 8080 after 3 ms: Could not connect to server"),
        ("RESOLVE: Cannot resolve host address: vpn.holt.example:1194 (Name or service not known)", "RESOLVE: Cannot resolve host address: [name removed]:1194 (Name or service not known)"),
        ("Unable to connect to anna-laptop", "Unable to connect to [name removed]"),
        ("Unable to connect to anna-laptop.tail12ab.ts.net", "Unable to connect to [name removed]"),
        ("connect nas.local:445 failed", "connect [name removed]:445 failed"),
        ("updating holt.duckdns.org: failed", "updating [name removed]: failed"),
        ("GET http://nas.lan:5000/ returned 502", "GET http://[name removed]:5000/ returned 502"),
        ("Server holt-nas does not support DNSSEC", "Server [name removed] does not support DNSSEC"),
        ("Name or service not known: `home.holt.example:51820'", "Name or service not known: `[name removed]:51820'"),
        ("ping: holtnas: Name or service not known", "ping: [name removed]: Name or service not known"),
        ("dial tcp: lookup nas.holt.example on 127.0.0.53:53: no such host", "dial tcp: lookup [name removed] on [address removed]:53: no such host"),
        ("getaddrinfo ENOTFOUND holtnas", "getaddrinfo ENOTFOUND [name removed]"),
        ("connected to 'Holt Server'", "connected to '[name removed]'"),
        ("No route to host: holtnas", "No route to host: [name removed]"),
        ("Connection to holtnas closed by remote host.", "Connection to [name removed] closed by remote host."),
        ("Failed to connect to https://cloud.holt.example/status", "Failed to connect to https://[name removed]/status"),
        ("connect ECONNREFUSED holtnas:3000", "connect ECONNREFUSED [name removed]:3000"),
        ("dial tcp holt-nas:5432: connect: refused", "dial tcp [name removed]:5432: connect: refused"),
        ("java.net.UnknownHostException: holtnas", "java.net.UnknownHostException: [name removed]"),
        ("Hostname set to <holtnas>.", "Hostname set to <[name removed]>."),
        ("nfs: server holtnas not responding, still trying", "nfs: server [name removed] not responding, still trying"),
        ("Failed to resolve 'holtnas'", "Failed to resolve '[name removed]'"),
        ("Remote host holtnas closed the connection", "Remote host [name removed] closed the connection"),
        ("Verbinding met holtnas mislukt", "Verbinding met [name removed] mislukt"),
        ("wss://holtnas:8123/api failed", "wss://[name removed]:8123/api failed"),
        ("Accepted connection from holtnas:51515", "Accepted connection from [name removed]:51515"),
        ("DNSSEC validation failed for question cloud.holt.example IN A: no-signature", "DNSSEC validation failed for question [name removed] IN A: no-signature"),
        ("Connected to tv.lan and dev.holt.xyz", "Connected to [name removed] and dev.holt.xyz"),
        ("connect to dev.holt.xyz failed", "connect to [name removed] failed"),
        ("Resolving nas.holt.example (nas.holt.example)... failed: Name or service not known.", "Resolving [name removed] ([name removed])... failed: Name or service not known."),
        ("connect to holtnas failed, holtnas is down", "connect to [name removed] failed, [name removed] is down"),
        ("DNS lookup failed for cloud.holt.example", "DNS lookup failed for [name removed]"),
        ("Hostname holtnas could not be found", "Hostname [name removed] could not be found"),
        ("[RESOLVED] wlan<n>: could not resolve host nas<n>", "[RESOLVED] wlan<n>: could not resolve host [name removed]"),
    ], false);
}

#[test]
fn a_token_behind_the_word_host_still_goes_whole() {
    let l = "Extension host: Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ4In0.abcDEF123 rejected";
    assert_eq!(scrub(l, &maren()), "Extension host: Bearer [removed] rejected");
    assert_eq!(scrub_for_claude(l, &maren()), "Extension host: Bearer [code removed] rejected");
}

#[test]
fn well_known_servers_and_common_words_stay_in_a_sentence() {
    let lines = [
        "curl: (6) Could not resolve host: geo.mirror.pkgbuild.com",
        "error: failed retrieving file 'core.db' from mirror.example.org : Could not resolve host: mirror.example.org",
        "Failed to connect to api.steampowered.com port 443 after 3 ms: Could not connect to server",
        "Could not resolve host: github.com",
        "ssh: connect to host localhost port 22: Connection refused",
        "could not connect to localhost:631",
        "Failed to connect to bus: No such file or directory",
        "Failed to connect to PipeWire daemon",
        "Failed to connect to Wayland display",
        "Failed to connect to the X server",
        "unable to connect to socket: Connection refused",
        "Could not connect to display :0",
        "failed to connect to org.freedesktop.Notifications",
        "Failed to connect to session manager",
        "No route to host",
        "Host key verification failed.",
        "Failed to resolve group 'plugdev': Unknown group",
        "Failed to resolve symbol foo",
        "scsi host0: ahci",
        "host bridge window ignored",
        "Reached target Host and Network Name Lookups.",
        "invalid address: 0x0",
        "bad address: null",
        "jdk.internal.misc loaded by java.base",
        "rc.local is not executable",
        "Could not resolve proxy: Name or service not known",
        "connection to server lost",
        "docker: unable to connect to host.docker.internal",
        "HDMI-A-1 connected to CRTC 2",
        "connect to 5G",
        "took a bus_lock trap at address: <hex>",
        "dial tcp <addr>:<n>: connect: connection refused",
        "unit 'dbus-org.freedesktop.home<n>.service' could not be found",
        "loading plugin id=io.containerd.transfer.v1.local",
        "not running at top speed; connect to a high speed hub",
        "hostname: static hostname changed",
        "TDX not supported by the host platform",
        "connected to eDP-1",
        "Could not connect to pipewire-0",
        "Failed to connect to NetworkManager",
        "Failed to connect to Mullvad daemon",
        "Unknown host key",
        "Server crash detected",
        "server error 500",
        "peer disconnected",
        "resolve merge conflicts",
        "Connection to the display server lost",
    ];
    let c = maren();
    let bad: Vec<String> = lines.iter().flat_map(|l| [scrub_for_claude(l, &c), scrub(l, &c)].map(|s| (l, s))).filter(|(l, s)| s != *l).map(|(l, s)| format!("{l}\n  got {s}")).collect();
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

#[test]
fn a_folder_that_may_be_called_after_somebody_goes_from_under_mnt_and_srv() {
    shown_as("app", &[
        ("open /srv/anna/akte.pdf: denied", "open /srv/[folder]/…: denied"),
        ("Mounting /mnt/anna...", "Mounting /mnt/[folder]..."),
        ("Mounting /mnt/Holt Scheiding...", "Mounting /mnt/[folder]..."),
        ("Failed to mount /mnt/Scheiding.", "Failed to mount /mnt/[folder]."),
        ("cwd=\"/srv/Holt Scheiding\"", "cwd=\"/srv/[folder]\""),
        ("chdir_current_service: vfs_ChDir(/srv/Familie Foto's) failed", "chdir_current_service: vfs_ChDir(/srv/[folder]) failed"),
        ("cannot stat '/mnt/zaak holt/x'", "cannot stat '/mnt/[folder]/…'"),
        ("cannot stat /mnt/zaak holt/x", "cannot stat /mnt/[folder]/…"),
        ("cannot stat /mnt/Backup Anna/x", "cannot stat /mnt/[folder]/…"),
        ("mnt-anna.mount: Failed with result 'exit-code'.", "mnt-[folder].mount: Failed with result 'exit-code'."),
        ("media-Holt\\x20foto.mount: Mount process exited", "media-[folder].mount: Mount process exited"),
        ("media-maren-Holt\\x20foto.mount: Mount process exited", "media-[folder].mount: Mount process exited"),
        ("srv-holt-2026-x.automount: Got automount request", "srv-[folder].automount: Got automount request"),
        ("LABEL=Zonneveld not found", "LABEL=[folder] not found"),
        ("root=LABEL=\"Holt foto\" rw", "root=LABEL=\"[folder]\" rw"),
        ("cryptdevice=PARTLABEL=holtcrypt:root rw", "cryptdevice=PARTLABEL=[folder]:root rw"),
        ("Unlocked /dev/sdb1 as /dev/dm-2 (label Zonneveld foto)", "Unlocked /dev/sdb1 as /dev/dm-2 (label [folder])"),
        ("formatted as swap (label \"zram0\", uuid x) and ext4 (label \"Holt foto\", uuid x)", "formatted as swap (label \"zram0\", uuid x) and ext4 (label \"[folder]\", uuid x)"),
        ("cannot open /mnt/Anna's drive/x: denied", "cannot open /mnt/[folder]/… denied"),
        ("bind /srv/anna:/data", "bind /srv/[folder]:/…"),
        ("at=/mnt/anna,rw,noatime", "at=/mnt/[folder],rw,noatime"),
        // The rest is as it was: common words, and their numbers.
        ("cannot stat /mnt/games/x, /mnt/Data2/y", "cannot stat /mnt/games/… /mnt/Data2/…"),
        ("/mnt/usb Device or resource busy", "/mnt/usb Device or resource busy"),
        ("/mnt/disk<n>/x and /srv/www/x and /srv/nfs", "/mnt/disk<n>/x and /srv/www/… and /srv/nfs"),
        ("mnt-games.mount: Deactivated successfully.", "mnt-games.mount: Deactivated successfully."),
        ("LABEL=backup and LABEL=EFI", "LABEL=backup and LABEL=EFI"),
    ], true);
    // By-label names and deeper folders are cut to two folders in a question, but the report shows them.
    for (l, want) in [("Mounting /mnt/Holt Scheiding...", "Mounting /mnt/[folder]..."), ("LABEL=Zonneveld not found", "LABEL=[folder] not found"), ("/dev/disk/by-label/Zonneveld: not there", "/dev/disk/by-label/[folder]: not there"), ("/mnt/anna/a/b: x", "/mnt/[folder]/a/b: x")] {
        assert_eq!(scrub(l, &maren()), want);
    }
    // An account's own folder outside the home folder.
    assert_eq!(scrub_for_claude("read /data/maren/a/b and /media/maren/a/b", &maren()), "read /data/[folder]/… and /media/user/…");
    assert_eq!(scrub_for_claude("read /opt/maren/a/b", &maren()), "read /opt/[folder]/…");
}

#[test]
fn the_name_in_front_of_an_e_mail_address_goes_with_it() {
    shown_as("app", &[
        ("gpg: encrypted for \"Anna Zonneveld <anna@holt.example>\": No secret key", "gpg: encrypted for \"[name removed] <[e-mail removed]>\": No secret key"),
        ("gpg: Good signature from \"Anna Zonneveld (work) <anna@holt.example>\" [unknown]", "gpg: Good signature from \"[name removed] <[e-mail removed]>\" [unknown]"),
        ("From: Anna van der Zonneveld <anna@holt.example>", "From: [name removed] <[e-mail removed]>"),
        ("From: \"Zonneveld, Anna\" <anna@holt.example>", "From: \"[name removed]\" <[e-mail removed]>"),
        ("message from anna zonneveld <anna@holt.example> rejected", "message from [name removed] <[e-mail removed]> rejected"),
        ("author=Anna Z. <anna@holt.example>", "author=[name removed] <[e-mail removed]>"),
        ("Dr. Anna O'Holt-Zonneveld <anna@holt.example>", "[name removed] <[e-mail removed]>"),
        ("sending mail to anna (anna@holt.example) failed", "sending mail to [name removed] ([e-mail removed]) failed"),
        ("gpg: \u{201c}Anna Holt\u{201d} <anna@holt.example>", "gpg: \u{201c}[name removed]\u{201d} <[e-mail removed]>"),
        ("sent to <anna@holt.example>", "sent to <[e-mail removed]>"),
        ("reply to: <anna@holt.example>", "reply to: <[e-mail removed]>"),
        ("error: maximum authentication attempts exceeded for invalid user anna from 203.0.113.9 port 4", "error: maximum authentication attempts exceeded for invalid user [name removed] from [address removed] port 4"),
        ("maximum authentication attempts exceeded for anna from host7", "maximum authentication attempts exceeded for [name removed] from host7"),
    ], false);
}

#[test]
fn a_private_key_and_a_password_under_a_line_go_whole() {
    for (raw, want) in [
        ("x\n-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA7n0xabcd\nQ9x/ab+cdEFgh==\n-----END RSA PRIVATE KEY-----\nloaded", "x -----BEGIN RSA PRIVATE KEY----- [removed] [removed] -----END RSA PRIVATE KEY----- loaded"),
        ("-----BEGIN PRIVATE KEY-----\nabc def\nQ9x", "-----BEGIN PRIVATE KEY----- [removed] [removed]"),
        ("key=-----BEGIN EC PRIVATE KEY----- Q9x/ab cdE -----END EC PRIVATE KEY----- bad", "key=-----BEGIN EC PRIVATE KEY----- [removed] -----END EC PRIVATE KEY----- bad"),
        ("cannot parse -----BEGIN OPENSSH PRIVATE KEY----- Q9x/ab", "cannot parse -----BEGIN OPENSSH PRIVATE KEY----- [removed]"),
        ("-----BEGIN CERTIFICATE-----\nabc\n-----END CERTIFICATE-----", "-----BEGIN CERTIFICATE----- abc -----END CERTIFICATE-----"),
        ("PASSWORD\n========\nrosebud77", "PASSWORD ======== [removed]"),
        ("Password:\n---------\nrosebud77\nready", "Password: --------- [removed] ready"),
    ] {
        assert_eq!(sent("example-app", raw), want, "{raw:?}");
    }
}

#[test]
fn a_long_line_of_lead_words_is_read_in_reasonable_time() {
    let start = std::time::Instant::now();
    for part in ["host a ", "connect to holt ", "the host name: ", "/mnt/a ", "Anna <x@y.example> ", "nas.local "] {
        scrub_for_claude(&part.repeat(16_384 / part.len()), &maren());
    }
    assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
}

/// The names of damaged files a check of the files writes into the log: they are relative to a part of the file system,
/// so nothing about them says "path". None of a name may leave, whatever is in it, also when the line was cut or folded.
#[test]
fn no_file_name_from_a_check_of_the_files_leaves() {
    let c = ScrubCtx::new(Path::new("/home/maren"), &["maren"], &["lumen-desk"]);
    let lines = |name: &str| {
        [
            // 7.x, 6.x and 5.15, each as its kernel writes it; the short one is what ordinary reads of newer kernels add.
            format!("BTRFS warning (device dm-0): scrub: checksum error at logical 405158551552 on dev /dev/mapper/example-root, physical 407314423808 root 256 inode 1283062 offset 1409286144 length 4096 links 3 (path: {name})"),
            format!("BTRFS warning (device dm-0): checksum error at logical 405158551552 on dev /dev/mapper/example-root, physical 407314423808, root 256, inode 1283062, offset 1409286144, length 4096, links 3 (path: {name})"),
            format!("BTRFS warning (device sda2 state C): i/o error at logical 4096 on dev /dev/sda2, physical 8192, root 5, inode 300, offset 0, length 4096, links 1 (path: {name})"),
            format!("BTRFS warning (device dm-0): scrub: header error at logical 4096 on dev /dev/sda2, physical 8192 root 5 inode 300 offset 0 length 4096 links 1 (path: {name}"),
        ]
    };
    for (name, words) in [
        ("films/Zonsondergang.mkv", &["Zonsondergang", "films", "mkv"][..]),
        ("Zonsondergang", &["Zonsondergang"]),
        ("projects/Ontslag Petra (2024) (path: x).odt", &["Ontslag", "Petra", "odt", "projects", "2024"]),
        ("two\nlines/Zonsondergang.txt", &["Zonsondergang", "lines"]),
        ("tab\there/Zonsondergang\u{200b}.txt", &["Zonsondergang", "here"]),
        ("a) b/Zonsondergang", &["Zonsondergang"]),
    ] {
        for raw in lines(name) {
            for source in ["kernel", ""] {
                let norm = crate::logs::normalize(&raw);
                let reads = [
                    ("a question", crate::report::scrub::message_for_claude(source, &raw, &c).after),
                    ("its pattern", crate::report::scrub::scrub_pattern_for_claude(source, &norm, &c)),
                    ("the kept answer", scrub_for_claude(&norm, &c)),
                    ("explain this", crate::report::scrub::message_to_explain(&raw, &c)),
                    ("the health report", scrub(&raw, &c)),
                ];
                for (door, got) in reads {
                    assert!(!words.iter().any(|w| got.contains(w)), "{door}: {got}");
                    assert!(got.contains("error at logical") && got.contains("inode"), "the rest of the sentence stays: {door}: {got}");
                }
            }
        }
    }
}
