//! What may never leave: made-up secrets and names, each put into five shapes of log line, are looked for in the text
//! the question's preview shows, in what Send takes, in the tick boxes and in the health report. None may survive,
//! whole or as a word of it. Every name, password and address here is made up.

use super::*;
use crate::report::{build, ReportInput};
use std::path::Path;

const NOW: i64 = 1_796_860_800 + 18 * 3600; // 2026-12-10 18:00 UTC

/// This PC: the owner, two other people with an account on it, and its names.
fn ctx() -> ScrubCtx {
    ScrubCtx::new(Path::new("/home/maren"), &["maren", "anna92", "jonas", "k3vin", "tove-b"], &["desktop-7f3k2", "lumen-desk"]).with_names(&["Maren Holt,Room 4,,"])
}

fn asked(source: &str, line: &str) -> String {
    let group = QGroup { key: "k".into(), finding_id: "f".into(), title: String::new(), source: source.into(), norm: crate::logs::normalize_for(source, line), samples: vec![line.into()], count: 2, timing: "once, at 17:00".into() };
    let store = AskStore::default();
    let q = Question { groups: vec![group], distro: Some("Example Linux".into()), kernel: Some("6.18.1".into()) };
    let p = store.preview(q, Vec::new(), ctx(), "i", NOW);
    let shown: String = p.segments.iter().map(|s| s.text.as_str()).collect();
    let sent = store.take(&p.token, p.version, NOW).unwrap();
    assert_eq!(sent.text, p.text, "what is sent is what was shown");
    assert_eq!(shown, p.text);
    format!("{}\n{}", p.text, p.parts[0].title)
}

fn reported(line: &str) -> String {
    let i = ReportInput { version: "1".into(), now_s: NOW, crashes: Some(vec![(line.into(), "SIGSEGV".into())]), log: Some(crate::advice::LogFact { repeated: Some((line.into(), 7)), failed: vec![line.into()] }), ..Default::default() };
    build(&i, &ctx())
}

/// The secret itself and each of its words that could tell somebody something.
fn tells(secret: &str) -> Vec<String> {
    let low = secret.to_lowercase();
    let mut v: Vec<String> = low.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 4).map(String::from).collect();
    v.push(low);
    v
}

/// Every secret in every shape (`{}` is where it goes); `report` when the health report is looked at too.
fn none_survives(secrets: &[&str], shapes: &[(&str, &str)], report: bool) {
    assert!(shapes.len() >= 5);
    let mut left = Vec::new();
    for s in secrets {
        for (source, shape) in shapes {
            let line = shape.replace("{}", s);
            let mut outs = vec![("the question", asked(source, &line))];
            if report {
                outs.push(("the report", reported(&line)));
            }
            for (place, text) in outs {
                let low = text.to_lowercase();
                if let Some(t) = tells(s).iter().find(|t| low.contains(t.as_str())) {
                    let at = low.lines().find(|l| l.contains(t.as_str())).unwrap_or("").to_string();
                    left.push(format!("{t:?} of {line:?} is in {place}: {at}"));
                }
            }
        }
    }
    assert!(left.is_empty(), "{} left:\n{}", left.len(), left.join("\n"));
}

#[test]
fn no_password_survives_in_any_shape() {
    let secrets = ["hunter2", "Tr0ub4dor&3", "s3cr3t!pazz", "p@zzw0rd#1", "correcthorsebattery", "qwertz-9912", "Zi9(oo)kk", "mJ7,kP2,xx", "a;b;c9xx", "don'tpanic42", "x=y=z77q", "19841231", "0xDEADpw", "wrong-horse", "gr\u{fc}n-7-kiwi", "abc:/def9"];
    none_survives(&secrets, &[
        ("backup", "mount: bad option password={} rejected by the server"),
        ("example-app", r#"{"user": "x", "password": "{}", "retry": 3}"#),
        ("example-app", "login failed, passwd: {}"),
        ("systemd", "exec: backup-tool --password {} --verbose"),
        ("systemd", "Environment=PGPASSWORD={} psql exited with status 2"),
        ("sh", "curl -u someone:{} https://example.org/x"),
        ("sh", "sshpass -p {} ssh box"),
        ("sh", "mysql -h db -p{} films"),
        ("example-app", r#"sent {\"pwd\":\"{}\",\"n\":1} to the server"#),
        ("example-app", "the password is '{}' and it was refused"),
        ("example-app", "password for tove: {}"),
        ("example-app", "<login><password>{}</password></login>"),
    ], true);
}

#[test]
fn no_password_of_several_words_survives() {
    let secrets = ["correct horse battery staple", "my doggy ate 3 shoes", "blue maple, winter sunlight", "Rosen & Tulpen 77", "noone guesses these", "it's Tove's birthday"];
    none_survives(&secrets, &[
        ("example-app", "passphrase: {}"),
        ("wpa_supplicant", r#"psk="{}""#),
        ("example-app", r#"{"client_secret":"{}","x":1}"#),
        ("example-app", "password = '{}' was refused"),
        ("example-app", "wifi-security.psk={}"),
        ("example-app", "Passwd: {}"),
    ], true);
}

#[test]
fn no_token_or_key_survives() {
    let secrets = ["ghp_exampleToken0123456789abcd", "abcdefghijklmnop", "eyJhbGciOiJIUzI1NiJ9.e30.abcd", "ZXhhbXBsZTpzZWNyZXQ=", "k-live-77aa88bb", "482913", "plainwords"];
    none_survives(&secrets, &[
        ("example-app", "Authorization: Bearer {}"),
        ("example-app", "api_key={} refused"),
        ("example-app", "X-Auth-Token: {}"),
        ("example-app", "GET /v1/items?access_token={}&page=2 401"),
        ("example-app", "Cookie: theme=dark; session={}; lang=en"),
        ("example-app", r#"clientSecret: "{}", id: 4"#),
        ("example-app", "private key = {}"),
        ("example-app", "curl -H 'Authorization: Basic {}' https://example.org"),
    ], true);
}

#[test]
fn no_account_or_computer_name_survives() {
    let secrets = ["maren", "anna92", "jonas", "k3vin", "tove-b", "desktop-7f3k2", "lumen-desk"];
    none_survives(&secrets, &[
        ("sshd", "session opened for user {} by (uid=0)"),
        ("example-app", "cannot read /home/{}/.config/example/a.conf"),
        ("systemd-logind", "New session 4 of user {}."),
        ("example-app", "sync@{}.service: failed"),
        ("sudo", "{} : 3 incorrect password attempts ; TTY=pts/1 ; PWD=/home/{} ; USER=root ; COMMAND=/usr/bin/curl x"),
        ("example-app", "peer {} is not answering (try 3)"),
    ], true);
}

#[test]
fn no_network_name_survives_whatever_the_interface_is_called() {
    let secrets = ["HoltNet 5G", "Holt Family WiFi", "Maren's Netje", "FritzBox 7590 ABCD", "cafe-zeester", "Jonas' Hotspot", "Kantoor VPN", "2.4G zolder"];
    none_survives(&secrets, &[
        ("NetworkManager", "<warn>  [1796860800.1234] device (wlo1): Activation: failed for connection '{}'"),
        ("NetworkManager", "<info>  [1796860800.1234] policy: auto-activating connection '{}' (3f2a9c4d-5e6b-7a80-9b1c-2d3e4f5a6b7c)"),
        ("wpa_supplicant", "wlo1: Trying to associate with SSID '{}'"),
        ("wpa_supplicant", r#"wls1: CTRL-EVENT-SSID-TEMP-DISABLED id=0 ssid="{}" auth_failures=1 duration=10"#),
        ("iwd", "event: connect-info, ssid: {}"),
        ("kernel", r#"wlp0s20f3: could not join SSID "{}""#),
        ("NetworkManager", r#"<info> audit: op="connection-activate" uuid="3f2a9c4d-5e6b-7a80-9b1c-2d3e4f5a6b7c" name="{}" pid=812 uid=1000 result="success""#),
        ("NetworkManager", r#"keyfile: load: "/etc/NetworkManager/system-connections/{}.nmconnection": failed"#),
    ], true);
}

#[test]
fn no_private_file_name_survives() {
    let secrets = ["Documents/Tax 2019.pdf", "Photos/Anna (wedding) (1).jpg", "letters/Divorce papers.odt", "clients/Acme Corp/offer 3.docx", "diary.txt"];
    none_survives(&secrets, &[
        ("kernel", "BTRFS warning (device sda2): checksum error at logical 1 on dev /dev/sda2, physical 1, root 5, inode 257, offset 0, length 4096, links 1 (path: {})"),
        ("kernel", "BTRFS warning (device sda2): i/o error at logical 1 on dev /dev/sda2, links 1 (path: maren/{})"),
        ("example-app", "Cannot open /home/maren/Stuff/{}: Input/output error"),
        ("sudo", "maren : TTY=pts/1 ; PWD=/srv/work/{} ; USER=root ; COMMAND=/usr/bin/ls"),
        ("sudo", "maren : TTY=pts/1 ; PWD=/ ; USER=root ; COMMAND=/usr/bin/cp {} /media"),
        ("pkexec", "maren: Executing command [USER=root] [TTY=unknown] [CWD=/srv/{}] [COMMAND=/usr/bin/cp {} /media]"),
    ], true);
    // Files on other drives: the question only (the health report names the folder a crashed program is in).
    none_survives(&secrets, &[
        ("example-app", "Cannot open /run/media/maren/USB/{}: Input/output error"),
        ("example-app", "Could not open file \"/mnt/data/{}\": Permission denied"),
        ("example-app", "open '/mnt/Maren's Disk/x/{}' failed"),
        ("example-app", "saved /data/work/{}"),
        ("wine", r"err: cannot load C:\users\maren\{}"),
    ], false);
}

#[test]
fn no_bluetooth_address_or_network_share_survives() {
    none_survives(&["AA_BB_CC_DD_EE_F1", "0C-11-22-33-44-55", "a1_b2_c3_d4_e5_f6", "00_11_22_33_44_56"], &[
        ("bluetoothd", "/org/bluez/hci0/dev_{} failed"),
        ("wireplumber", "bluez_output.{}.1: suspended"),
        ("bluetoothd", "connect to dev_{}: Host is down"),
        ("wireplumber", "card bluez_card.{} has no profile"),
        ("bluetoothd", "Unable to pair {}"),
    ], true);
    none_survives(&["holt-nas", "nas-7f3k", "tresor.fritz.lan"], &[
        ("kernel", r"CIFS: VFS: \\{}\films error -13 on ioctl"),
        ("mount", "mount error(13): cannot mount //{}/films on /mnt/nas"),
        ("mount", "mount.nfs: access denied by server while mounting {}:/volume1/films"),
        ("gvfsd", "could not reach smb://{}/films/2026"),
        ("kernel", "nfs: server {} not responding, timed out"),
        ("mount", "mounting '//{}/films' failed"),
    ], true);
    none_survives(&["Family Photos", "Boekhouding 2019", "backups/desk"], &[
        ("kernel", r"CIFS: VFS: \\nas\{} error -13 on ioctl"),
        ("mount", "mount error(13): cannot mount //nas/{} on /mnt/nas"),
        ("mount", "mount.nfs: Connection refused for nas:/volume1/{} on /mnt/nas"),
        ("gvfsd", "could not reach smb://nas/{}"),
        ("mount", "mounting '//nas/{}' failed"),
    ], true);
}

#[test]
fn the_message_pattern_is_made_from_the_scrubbed_line() {
    // The names hold digits: scrubbing after the numbers became `<n>` left `anna<n>` and `desktop-<n>f<n>k<n>`.
    let t = asked("example-app", "Failed step 12 for anna92 on desktop-7f3k2");
    assert!(t.contains("Message pattern: Failed step <n> for user on this-pc\n"), "{t}");
    // A group that came without a line of its own: the pattern's names are still known.
    let g = QGroup { key: "k".into(), finding_id: "f".into(), title: String::new(), source: "example-app".into(), norm: "Failed step <n> for anna<n> on desktop-<n>f<n>k<n>".into(), samples: Vec::new(), count: 1, timing: String::new() };
    let q = Question { groups: vec![g], distro: None, kernel: None };
    let text = joined(&compose(&q, &[true], &ctx()));
    assert!(text.contains("Message pattern: Failed step <n> for user on this-pc\n"), "{text}");
    // What the scrubber put into the pattern is marked there too.
    let p = AskStore::default().preview(Question { groups: vec![QGroup { norm: "hello anna<n>".into(), samples: vec!["hello anna92".into()], ..q.groups[0].clone() }], distro: None, kernel: None }, Vec::new(), ctx(), "i", NOW);
    assert_eq!(p.segments.iter().filter(|s| s.marked && s.text == "user").count(), 2, "{:?}", p.segments);
}

// ---- fix round 1: the shapes a reviewer found, and their neighbours ----

#[test]
fn no_password_survives_in_a_list_a_sentence_or_a_pair() {
    let secrets = ["hunter2", "Tr0ub4dor&3", "correcthorsebattery", "p@zzw0rd#1", "k7-zomer-k7"];
    none_survives(&secrets, &[
        ("example-app", "run ['sshpass', '-p', '{}', 'ssh', 'box']"),
        ("example-app", "run ['tool', '--password', '{}', '-v']"),
        ("example-app", "run ['curl', '-u', 'tulp:{}', 'https://example.org']"),
        ("example-app", "run ['mysql', '-p{}', 'films']"),
        ("example-app", r#"exec ["tool","--password","{}"]"#),
        ("example-app", r#"exec: "tool" "--token" "{}" "--x""#),
        ("example-app", r#"spawn [\"tool\", \"--db-password\", \"{}\"]"#),
        ("example-app", r#"os.environ.setdefault("DB_PASSWORD", "{}")"#),
        ("example-app", "new password set to {}"),
        ("example-app", "password changed from {} to {}"),
        ("example-app", "password was updated to {}"),
        ("example-app", "password (attempt 2): {}"),
        ("example-app", "password attempt #3: {}"),
        ("example-app", "password typed was: {}"),
        ("example-app", "wachtwoord is {}"),
        ("example-app", "mot de passe : {}"),
        ("example-app", "Passwort: {}"),
        ("example-app", "contrase\u{f1}a: {}"),
        ("example-app", "has\u{142}o: {}"),
        ("example-app", "pw={}"),
        ("example-app", "bindpw={}"),
        ("mariadbd", "CREATE USER 'x'@'%' IDENTIFIED BY '{}'"),
        ("mariadbd", "ALTER USER x IDENTIFIED WITH caching_sha2_password BY '{}'"),
        ("example-app", "docker login -u tulp -p {} registry.example.org"),
        ("redis", "requirepass {}"),
        ("example-app", r#"{"name":"password","value":"{}"}"#),
        ("example-app", r#"{"value":"{}","name":"password"}"#),
        ("example-app", r#"<entry key="password">{}</entry>"#),
        ("example-app", "authorization=Bearer {}"),
        ("example-app", "proxy_authorization=Basic {}"),
        ("example-app", "auth: Digest {}"),
        ("sshd", "Invalid user {} from 192.0.2.7 port 51234"),
        ("sshd", "Failed password for invalid user {} from 192.0.2.7 port 51234 ssh2"),
        ("login", "FAILED LOGIN (1) on '/dev/tty1' FOR '{}', Authentication failure"),
        ("login", "FAILED LOGIN 2 FROM tty1 FOR {}, User not known to the underlying authentication module"),
        ("sudo", "unknown user: {}"),
        ("sudo", "unknown user {}"),
        ("su", "user {} unknown"),
        ("dovecot", "user unknown: {}"),
        ("audit", r#"op=PAM:authentication acct="{}" exe="/usr/bin/login" res=failed"#),
    ], true);
}

#[test]
fn no_password_survives_in_neighbouring_shapes() {
    // Shapes like the ones above that somebody could think of next; `|` stands for a new line.
    let shapes = [
        "Popen(['sudo', '-S', 'passwd'], input='{}')", "argv[1]='--pass' argv[2]='{}'", "args: --password, {}, --host, db", "[--password, {}, --host, db]", "['openssl', 'enc', '-k', '{}']", "['zip', '-P', '{}', 'x.zip']", r#"{"args": ["-p", "{}"], "cmd": "sshpass"}"#, r#"spawn("sshpass", ["-p", "{}", "ssh"])"#, "Array ( [password] => {} [user] => tulp )", "auth could not identify password for [{}]", r#"config["password"] = "{}""#, "$conf['db']['pass'] = '{}';", "list[password] = {}", "[password] {}1x", r#"{"passwords": {"tulp": "{}"}}"#, r#"{"password": ["{}", "x"]}"#,
        "password is: {}", "password '{}' not accepted", "password {}", "your new password is {}.", "generated password {} for user tulp", "A temporary password is generated for root@localhost: {}", "entered '{}' as password", "user tulp with password {}", "login tulp:{} failed", "password mismatch: {} != other", "password mismatch: expected '{}', got 'other'",
        "wrong password: {}", "bad password {}", "Neues Passwort gesetzt: {}", "Passwort falsch: {}", "wachtwoord gewijzigd naar {}", "USER tulp PASS {}", "AUTH {}", "passphrase for key 'x': {}", "--pw {}", "xfreerdp /u:tulp /p:{} /v:pc", "openssl rsa -passin pass:{}", "restic --password-command 'echo {}'", "set -x API_TOKEN {}",
        "ALTER USER tulp WITH PASSWORD '{}';", r#"masterauth "{}""#, "- name: DB_PASSWORD|  value: {}", r#"<setting name="password"><value>{}</value></setting>"#, "<key>password</key><string>{}</string>", "Password|{}", "Password:||{}|ok", "psk|=|{}", "the password|is|{}", "argv:|  sshpass|  -p|  {}|  ssh", "- --password|- {}", "password: >|  {}",
        "password #2: {}", "password, attempt 2: {}", "password has been changed to {}", "old password {}, new password {}", "password '{}' changed to '{}'", "replaced password {} with {}", "{} is the password for tulp", "{} is the wrong password", "password \u{2192} {}", "password - {}", "password\u{2026}: {}", "pswd: {}", "secret word: {}", "username/password tulp/{}1x", "echo {} PIPE sudo -S true",
        "pam_unix(sshd:auth): authentication failure; logname= uid=0 euid=0 tty=ssh ruser= rhost=192.0.2.7  user={}", "bad username [{}]", "user [{}] not found", "Authentication failed for user \"{}\"", "{} is not in the sudoers file", "Connection closed by invalid user {} 192.0.2.7 port 4 [preauth]", "invalid login name {}", "Failed password for {} from 192.0.2.7 port 4 ssh2",
    ];
    let shapes: Vec<(&str, String)> = shapes.iter().map(|s| ("example-app", s.replace('|', "\n").replace("PIPE", "|"))).collect();
    // Only the question: the health report names services and programs and holds no log line.
    none_survives(&["hunter2", "tulpenbol"], &shapes.iter().map(|(a, b)| (*a, b.as_str())).collect::<Vec<_>>(), false);
}

#[test]
fn no_password_that_starts_like_a_message_survives() {
    let secrets = ["no more secrets 9", "true love waits 77", "wrong side of town", "denied poets society", "correct horse battery staple", "ok kompjoeter 1997", "none shall enter 42", "bad wolf 2005"];
    none_survives(&secrets, &[
        ("example-app", "psk={}"),
        ("example-app", "password={}"),
        ("example-app", "passphrase: {}"),
        ("example-app", "wachtwoord: {}"),
        ("example-app", "password for tove: {}"),
        ("example-app", "password set to '{}'"),
        ("example-app", "password (attempt 1): {}"),
        ("example-app", "the password is {}"),
        ("example-app", "wifi.psk = {}"),
    ], true);
}

#[test]
fn no_unquoted_network_name_survives() {
    let secrets = ["my little hut net", "Holt Garden", "the promised lan", "zolderkamer", "rose garden 5g", "Pretty Fly 4 a Zebra"];
    none_survives(&secrets, &[
        ("NetworkManager", "<info>  [1796860800.1234] device (wlo1): Activation: (wifi) access point: {} (secured)"),
        ("NetworkManager", "device (wlo1): Activation: (wifi/hidden) starting connection {}"),
        ("wpa_supplicant", "wlo1: Trying to associate with SSID {}"),
        ("plasmashell", "Failed to activate connection {}: timed out"),
        ("NetworkManager", "device (wlo1): no secrets for connection {}"),
        ("example-app", "WiFi: joined {}"),
        ("example-app", "wlan0: connected to {}"),
    ], true);
    // Only the program's name says that these are about networks; the health report has no program's name with a line.
    none_survives(&secrets, &[
        ("iwd", "Connected to {}"),
        ("nm-applet", "connecting to {}"),
        ("NetworkManager", "activation error: 'connection to {} timed out'"),
        ("NetworkManager", "failed: 'no such network \"{}\"'"),
        ("NetworkManager", "error: connection {} has no such secret"),
    ], false);
}

#[test]
fn no_document_name_or_server_login_survives() {
    let secrets = ["Zonneveld", "Ontslag Zonneveld", "zonneveld-akte", "2031 Zonneveld", "Zonneveld (definitief)"];
    none_survives(&secrets, &[
        ("example-app", "{}/akte 3.pdf: Failed to copy"),
        ("example-app", "Zaken/{}.pdf: Failed to copy"),
        ("cupsd", "Printing \"{}.pdf\""),
        ("cupsd", "[Job 12] Printing {}.pdf"),
        ("example-app", "open ./{}/akte.pdf failed"),
        ("example-app", "could not read ../{}/foto.jpg: No such file or directory"),
        ("example-app", "title '{}.odt \u{2014} LibreOffice Writer' closed"),
        ("example-app", "copied {}/scan.png to the drive"),
        ("example-app", "open \"/home/maren/{}.odt\" failed"),
        ("example-app", "thumbnail for file:///mnt/data/{}.jpg failed"),
    ], true);
    none_survives(&["holt-nas", "nas-7f3k", "tresor.fritz.lan"], &[
        ("example-app", "copy sftp:tulp@{}:/volume1/backup failed"),
        ("rsync", "rsync: tulp@{}:backup/x: failed"),
        ("ssh", "ssh tulp@{}: Permission denied"),
        ("example-app", "cannot reach sftp://{}/volume1/backup"),
        ("rsync", "rsync://{}/films/x: denied"),
        ("example-app", "mounting tulp@{}:/srv on /mnt"),
    ], true);
}

/// Every way a line can break, and every way a colour can be written. None may join two words, hide one, or carry a
/// secret past the word that announces it.
const BREAKS: &[&str] = &["\n", "\r\n", "\r", "\t", "\u{b}", "\u{c}", "\u{85}", "\u{2028}", "\u{2029}", "\u{a0}", "\u{2003}", "\u{0}", "\u{1f}", "\n\n", "\n    ", " \n", "\\n", "#012", "\\t"];
const COLOURS: &[(&str, &str)] = &[
    ("\u{1b}[31m", "\u{1b}[0m"), ("\u{1b}[1;38;5;208m", "\u{1b}[m"), ("\u{9b}31m", "\u{9b}0m"), ("[31m", "[0m"), ("\\x1b[31m", "\\x1b[0m"), ("\\033[1;31m", "\\033[0m"), ("\\u001b[31m", "\\u001b[39m"), ("#033[31m", "#033[0m"), ("^[[31m", "^[[0m"), ("\\e[31m", "\\e[0m"),
    ("\u{1b}]8;;https://example.org\u{7}", "\u{1b}]8;;\u{7}"), ("\u{1b}[K", "\u{1b}[2K"), ("\u{1b}(B\u{1b}[7m", "\u{1b}[27m"), ("\u{200b}", "\u{200b}"), ("\u{202e}", "\u{202c}"), ("\u{7}", "\u{1}"),
];

/// `shape` with its secret over several lines and in colours, in many ways.
fn dressed(shape: &str) -> Vec<String> {
    let mut v = Vec::new();
    for b in BREAKS {
        v.push(format!("Starting up{b}{shape}{b}Shutting down"));
        // A break where a space stood, before and after the secret.
        if shape.contains(" {}") {
            v.push(shape.replace(" {}", &format!("{b}{{}}")));
        }
        if shape.contains("{} ") {
            v.push(shape.replace("{} ", &format!("{{}}{b}")));
        }
    }
    for (on, off) in COLOURS {
        v.push(format!("{on}{shape}{off}"));
        v.push(shape.replace("{}", &format!("{on}{{}}{off}")));
        // Every word in its own colour.
        if on.len() < 6 {
            v.push(shape.split(' ').map(|w| if w.is_empty() { String::new() } else { format!("{on}{w}{off}") }).collect::<Vec<_>>().join(" "));
        }
    }
    v
}

#[test]
fn nothing_private_survives_over_several_lines_or_in_colours() {
    type Shapes<'a> = &'a [(&'a str, &'a str)];
    let all: &[(&[&str], Shapes)] = &[
        (&["hunter2", "correct horse battery staple"], &[
            ("example-app", "login failed, password: {} was used"),
            ("example-app", "password={} rejected"),
            ("example-app", "the password is {}"),
        ]),
        (&["hunter2"], &[
            ("example-app", "exec backup-tool --password {} --verbose"),
            ("sshd", "Invalid user {} from 192.0.2.7 port 51234"),
            ("example-app", "Authorization: Bearer {}"),
            ("example-app", "run ['tool', '--password', '{}']"),
        ]),
        (&["maren", "desktop-7f3k2"], &[("example-app", "login {} failed"), ("example-app", "hello {}, welcome"), ("example-app", "{} is here")]),
        (&["192.0.2.77", "AA_BB_CC_DD_EE_F1"], &[("example-app", "lost {} again")]),
        (&["Zonneveld"], &[
            ("example-app", "Failed to open /home/maren/Documents/Ontslag {}.odt again"),
            ("example-app", "mount //nas/{} failed"),
            ("example-app", "could not print Zaken/{}.pdf now"),
            ("wpa_supplicant", "wlo1: associate with SSID {}"),
            ("sudo", "maren : TTY=pts/1 ; PWD=/ ; USER=root ; COMMAND=/usr/bin/cp {} /media"),
        ]),
    ];
    for (secrets, shapes) in all {
        for (source, shape) in *shapes {
            let shapes: Vec<(&str, String)> = dressed(shape).into_iter().map(|s| (*source, s)).collect();
            let shapes: Vec<(&str, &str)> = shapes.iter().map(|(a, b)| (*a, b.as_str())).collect();
            none_survives(secrets, &shapes, true);
        }
    }
    // Two harmless words never become one either.
    for b in BREAKS.iter().filter(|b| !b.starts_with(['\\', '#'])) {
        assert!(asked("example-app", &format!("disk{b}full")).contains("disk full") || asked("example-app", &format!("disk{b}full")).contains("disk  "), "{b:?}");
    }
}
