//! Private things a log line gives away by its shape rather than by a known name: a password after its word, the
//! arguments of a command run as another user, Wi-Fi and connection names, file names inside a drive, network shares
//! and Bluetooth addresses. One line in, the same line out with only those parts replaced; the words around them stay,
//! because they say what went wrong. When it cannot be told where a secret ends, more is taken out, not less.

use super::files::{cut_files, cut_folders};
use super::spoken::{cut_spoken, cut_typed_names};
use regex::Regex;
use std::sync::OnceLock;

pub const REMOVED: &str = "[removed]";
pub const ARGUMENTS: &str = "[arguments removed]";
pub const PATH: &str = "[path removed]";
pub const SHARE: &str = "[share removed]";
pub const NAME: &str = "[name removed]";
pub const ADDRESS: &str = "[address removed]";

/// `l` (one line, no line end) without the private parts this file knows. `source` is the program that wrote the
/// line, or "" when only the line itself can tell.
pub fn cut_line(l: &str, source: &str) -> String {
    let t = cut_commands(names_a_damaged_file(l).as_deref().unwrap_or(l));
    let t = cut_secrets(&cut_spoken(&t));
    let t = cut_typed_names(&t);
    let t = cut_inner_paths(&t);
    let t = cut_shares(&t);
    let t = cut_folders(&cut_files(&t));
    let t = cut_network_names(&t, source);
    cut_bluetooth(&t)
}

/// The kernel's sentence on a damaged file without the file's name, or None for any other line. The name is relative to a
/// part of the file system and may hold anything, a bracket or a line break too, so all of the rest goes.
pub(super) fn names_a_damaged_file(l: &str) -> Option<String> {
    let (at, start) = (l.find(" error at logical ")?, "(path: ");
    let name = at + l[at..].find(start)? + start.len();
    l[..at].contains("BTRFS").then(|| format!("{}[path removed])", &l[..name]))
}

struct Patterns {
    // commands
    command: Regex,
    work_dir: Regex,
    env: Regex,
    log_user: Regex,
    continued: Regex,
    doas_ran: Regex,
    doas_no: Regex,
    subject: Regex,
    run_unit: Regex,
    cron: Regex,
    execve: Regex,
    proctitle: Regex,
    // secrets
    key: Regex,
    option: Regex,
    login: Regex,
    glued_login: Regex,
    by_program: [Regex; 4],
    said: Regex,
    whose: Regex,
    setting: Regex,
    element: Regex,
    bearer: Regex,
    bearer_rest: Regex,
    key_block: Regex,
    scheme: Regex,
    service_key: Regex,
    opener: Regex,
    pair: Regex,
    // shares
    share_url: Regex,
    share_slash: Regex,
    share_back: Regex,
    share_nfs: Regex,
    share_words: Regex,
    share_server: Regex,
    share_login: Regex,
    share_rel: Regex,
    login_at: Regex,
    // networks
    net_known: Regex,
    net_shape: Regex,
    ssid: Regex,
    id_str: Regex,
    net_file: Regex,
    connman: Regex,
    netctl: Regex,
    after_device: Regex,
    device_quoted: Regex,
    after_name_word: Regex,
    whole_name: Regex,
    after_mac: Regex,
    reason: Regex,
    // Bluetooth
    spaced_mac: Regex,
}

/// The words a secret follows. A key is read whole (`client_secret`, `PGPASSWORD`, `userPassword`), and it counts
/// when it ends with one of these; `kind_of` has the last say.
pub const WORDS: &str = r"mot de passe|mdp|contrase(?:ñ|n\x{303}?)a|senha|palavra-passe|has(?:ł|l)o|heslo|parola|clave|l(?:ö|o)senord|adgangskode|passord|salasana|jelsz(?:ó|o)|пароль|密码|密碼|パスワード|pw|pswd|passw|(?:seed|recovery|backup|key|secret|pass|mnemonic)[ _-]?(?:phrase|words?)|mnemonic|(?:secret|security)[ _-]?answer|passwords?|passwd|passphrase|passcode|passwort|kennwort|wachtwoord|pass|pwd|psk|secrets?|tokens?|authorization|auth|cookies?|credentials?|creds|pin(?:[ _-]?code)?|otp(?:[ _-]?code)?|(?:verification|one[ _-]?time)[ _-]?code|(?:api|private|access|secret|shared|signing|encryption|recovery|master|session|auth|network|wifi|wep|wpa)[ _-]?keys?";

fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| {
        let re = |s: &str| Regex::new(s).expect("fixed pattern");
        Patterns {
            command: re(r"\bCOMMAND="),
            work_dir: re(r"\b((?:OLD)?PWD|CWD)=[/~]"),
            env: re(r"( ENV=).*?( ; |$)"),
            log_user: re(r"(^|[:\s])([^\s:;]+)( : (?:TTY=|\(command continued\)|\d+ incorrect|user NOT|command not|a password|unable to|problem |sorry|no tty|[^;]* ; TTY=))"),
            continued: re(r"(\(command continued\)) .+$"),
            doas_ran: re(r"(\bran command )(\S+)(.*)( as \S+ from ).+$"),
            doas_no: re(r"(\b(?:command not permitted|failed command) for [^\s:]+: )(\S+)( .+)$"),
            subject: re(r"(\b(?:unix-process:[^\s\[]+|system bus name [^\s\[]+) \[)(.*?)(\](?: \(|, |\.?$))"),
            run_unit: re(r"(\[(?:systemd-run|run0)\] )(\S+)( .+)$"),
            cron: re(r"(\bCMD \()(\S+)( .+)(\))$"),
            execve: re(r#"(\ba0=(?:"[^"]*"|\S+))((?: a\d+(?:\[\d+\])?=(?:"[^"]*"|\S+))+)"#),
            proctitle: re(r#"(\bproctitle=)(?:"[^"]*"|\S+)"#),
            key: re(&format!(r#"(?i)([\w.\-]*?(?:{WORDS})\d{{0,3}})(\\*["'`\x{{201d}}\x{{2019}}\x{{201c}}\x{{bb}}\x{{300d}}])?[ \t]*(?::=|=>|->|→|[=:：＝]|%(?:25)*3[AaDd])[ \t]*"#)),
            option: re(&format!(r#"(?i)(?:^|[\s"'(=\[,{{>])(-{{1,2}}[\w.\-]*?(?:{WORDS}|pass(?:word|phrase|wd)?[_-]?(?:command|cmd|eval))\d{{0,3}})(?:,[ \t]*|[ \t]+)"#)),
            login: re(r#"(?:^|[\s"'(])(?:-u|-U|--user|--proxy-user|--userpwd|--login|--creds|--basic-auth)(?:=|[ \t]+)"#),
            glued_login: re(r"\b(?:curl|wget)\b.*?\s-[uU]([^\s:=/-][^\s:]*:\S+)"),
            by_program: [re(r#"(?i)\b(?:(?:mysql\w*|mariadb[\w-]*|7z[az]?|7zz|unrar|rar)\b[^|;]*?\s-(?:hp|p)|sshpass\b[^|;]*?\s-p[ \t]*|(?:un)?zip\b[^|;]*?\s-P[ \t]*|redis-cli\b[^|;]*?\s-a[ \t]+|ldap\w+\b[^|;]*?\s-w[ \t]*|(?:smbclient|rpcclient|smbget|net)\b[^|;]*?\s-U[ \t]*[^\s%]+%|nmcli\b[^|;]*?\s(?:password|[\w.-]*psk)[ \t]+|wpa_passphrase[ \t]+)"#),
                re(r"\b(?:(?:docker|podman|buildah|skopeo|nerdctl|helm|oras|crane|oc|az)\b[^|;]*?\blogin\b[^|;]*?\s-p[ \t]*|(?:mongo\w*|cqlsh|rdesktop|influx|cypher-shell|clickhouse[\w-]*)\b[^|;]*?\s-p[ \t]+|(?:sqlcmd|isql|tsql|bcp|ipmitool|mosquitto\w*)\b[^|;]*?\s-P[ \t]*|valkey-cli\b[^|;]*?\s-a[ \t]+|\w*freerdp\d?\b[^|;]*?\s/p:|openssl\b[^|;]*?\s(?:pass:|-[kK][ \t]+)|lftp\b[^|;]*?\s-u[ \t]*[^\s,]+,|htpasswd\b[^|;]*?\s-\w*b\w*(?:[ \t]+-\w+)*[ \t]+\S+[ \t]+\S+[ \t]+)"),
                re(r"\bsnmp\w+\b[^|;]*?\s-A[ \t]*"),
                re(r"\bsnmp\w+\b[^|;]*?\s-X[ \t]*")],
            said: re(r"(?i)\b(password|passwd|passphrase|passcode|psk|secret|token|pin|credentials?)[ \t]+((?:is|was)[ \t]+)?"),
            whose: re(r#"(?i)\b(?:password|passwd|passphrase|passcode|psk|secret|token|pin|credentials?)[ \t]+(?:for|of|on)[ \t]+(?:[\w./@-]+[ \t]+){0,4}?(?:"[^"]*"|'[^']*'|[^\s:='"]+)(?:[ \t]*[:=]|[ \t]+(is|was)\b)[ \t]*"#),
            setting: re(r"(?:^|[\s'\x22])[A-Z][A-Z0-9_]*_(?:PASSWORD|PASSWD|PASSPHRASE|PASS|PWD|PSK|SECRET|TOKEN|KEY)[ \t]+"),
            element: re(&format!(r"(?i)<([\w:.-]*(?:{WORDS}))(?:\s[^<>]*)?>([^<]+)</")),
            key_block: re(r"(-----BEGIN [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----[ \t]*)(.*?)([ \t]*-----END|$)"),
            // The first piece may have gone as a code already.
            bearer_rest: re(r"(?i)\b(bearer[ \t]+\[code removed\](?:\.\[code removed\])*)\.[A-Za-z0-9_~+/=-][A-Za-z0-9._~+/=-]*"),
            bearer: re(r"(?i)\b(bearer[ \t]+)([A-Za-z0-9._~+/=-]{8,})"),
            scheme: re(r"(?i)\b((?:basic|digest|negotiate|ntlm|token|apikey)[ \t]+)([A-Za-z0-9._~+/-]{8,}={0,2})"),
            service_key: re(r"\b(?:gh[opsur]_|github_pat_|glpat-|sk-|xox[abprs]-|AKIA|ASIA|AIza)[A-Za-z0-9_-]{16,}"),
            opener: re(&format!(r#"^(?:<|[bur])?(\\*)([{OPENING}])"#)),
            pair: re(r#"^\s*\\*["']?[\w.%\[\]-]+\\*["']?\s*[=:]"#),
            share_url: re(r"(?i)\b(?:smb|cifs|nfs\d?|afp|davs?|webdavs?|sftp|sshfs|ssh|git\+ssh|scp|rsync|ftps?|ftpes|s3|gs|b2|rclone|vnc|rdp|spice|ldaps?|fish|mtp|gphoto2)://"),
            share_rel: re(r#"(?:^|[\s'"=(,\[<])(([A-Za-z0-9][\w.-]*)(?:::\w|:[\w~][\w.-]*/)[^\s'",;)\]]*)"#),
            share_login: re(r#"(?:^|[\s'"=(,\[<#])((?:[a-z]\w*:)?([\w.+-]+)@([A-Za-z0-9][\w.-]*|\[[0-9A-Fa-f:.%]+\]):([^\s'",;)\]]+))"#),
            login_at: re(r#"(?:^|[\s'"=(,\[<])([\w.+-]*[A-Za-z_][\w.+-]*@([A-Za-z0-9][\w.-]*))"#),
            share_slash: re(r#"(?:^|[\s'"=(,\[<])(//[^\s/'"]+/)"#),
            share_back: re(r#"(?:^|[\s'"=(,\[<])(\\{2,}[\w.-]{2,})"#),
            share_nfs: re(r#"(?:^|[\s'"=(,\[<])((?:[\w.-]+@)?([A-Za-z0-9][\w.-]*|\[[0-9A-Fa-f:.%]+\]):(/[^\s'",;:)\]/][^\s'",;:)\]]*))"#),
            share_words: re(r"(?i)\bnfs|mount|cifs|\bsmb|sshfs|rsync|\bscp\b|\bexports?\b|\bshares?\b"),
            share_server: re(r"(?i)((?:\bnfs|\blockd): server )(\S+)( (?:not responding|OK\b))"),
            net_known: re(r"(?i)networkmanager|nm-|wpa_supplicant|\biwd\b|wifi|wi-fi|wlan|wlp\d|\bssid\b|supplicant"),
            net_shape: re(r#"(?i)\bconnman|\biwctl\b|\bnmcli\b|\bwl[a-z]{0,3}[\d<]|\bmlan\d|\bessid\b|\bdevice \([^)]+\):|\bactivation: |auto-activating|\bconnection ['"][^:]|\bconnection-\w+"|\bdhcp[46] \(|system-connections|\.nmconnection\b|\baccess point\b|\bactivate connection\b|\bhotspot\b|\bwireless network\b|\bnetwork named\b|\bnetwork name[ \t]*[:=]|\bnetwork \S+(?: \S+){0,4} (?:dis|re)?connected\b|\bconnection (?:up|down) |\bcon (?:up|down) "#),
            ssid: re(r"(?i)(\be?ssid\s*[:=]\s*)[^'\x22\s][^\n]*"),
            id_str: re(r"(\bid_str=|\bconnection\.id\s*[:=]\s*)([^\]\s][^\]]*)"),
            net_file: re(r#"(/system-connections/|/var/lib/iwd/)(?:[^"]*?(\.nmconnection|\.psk|\.open|\.8021x)\b|[^'"]*(?:['"]|$))"#),
            connman: re(r"(?i)\bwifi_[0-9a-f]{12}_[0-9a-f]+(_[a-z]+)"),
            netctl: re(r"(\bnetctl(?:-\w+)?@)\S+?(\.service\b|\s|$)"),
            after_name_word: re(r"(?i)\b(?:(?:auto|re)?-?connect(?:ed|ing|ion|s)? (?:to|with)|pair(?:ed|ing)? with|tether(?:ed|ing)? to|nmcli(?: -\S+)* c\w* (?:up|down|modify|delete|show|edit|clone|export)(?: id)?|associat(?:ed?|ing|ion) (?:with|to)|(?:re)?join(?:ed|ing|s)?|roam(?:ed|ing|s)? to|switch(?:ed|ing)? to|wifi connect|station \S+ connect(?:-hidden)?|\bcon(?:nection)? (?:up|down|modify|delete|show|edit|clone|reload|monitor|export)(?: id)?|authenticat(?:ed?|ing) (?:with|to)|network name|network|connection|profile)(?:[ \t]*[:=])?[ \t]+"),
            after_device: re(r"(?i)\b(?:(?:to|with|from|by|of) (?:the )?)?device(?:[ \t]+name)?(?:[ \t]*[:=])?[ \t]+"),
            device_quoted: re(r#"(?i)\b(?:device|with|to|from|name|alias|phone)(?:[ \t]*[:=])?[ \t]*"([^"]+)""#),
            reason: re(r#"(?i)(?:\b(?:error|reason|message|failure|because|fail(?:ed|s)?|cause|warning|refused|denied|rejected|status)\b[^'"]*?[:=]|\b(?:error|reason|message|because|cause))[ \t]*[(<]?$"#),
            after_mac: re(r"(?i)([0-9a-f]{2}(?::[0-9a-f]{2}){5} \()([^()]*)\)"),
            whole_name: re(r"(?i)\b(?:access point|e?ssid|hotspot|(?:activat(?:e|ed|ing)|deactivat(?:e|ed|ing)|for|to|of|in|on|start(?:ing|ed)?|add(?:ing|ed)?) (?:the )?(?:(?:wi-?fi|wireless|vpn|wired|network|new) )?connection|wi-?fi network|wireless network|network named?|connection named?|activation (?:for|of))(?:[ \t]+named?)?(?:[ \t]*[:=])?[ \t]+"),
            spaced_mac: re(r"(?i)(^|[^0-9a-z])[0-9a-f]{2}(?:(?:[_:-]|\\x3a)[0-9a-f]{2}){5}($|[^0-9a-z])"),
        }
    })
}

// ---- where a quoted or unquoted value ends ----

fn alnum(c: Option<char>) -> bool {
    c.is_some_and(char::is_alphanumeric)
}

/// Where the quote `q` that opened just before `rest` closes. A quote inside a name (`'Maren's Net'`, `'Jonas' Net'`)
/// does not close it: a closing quote is not followed by a letter, and the next one after it opens something new.
pub fn closing_quote(rest: &str, q: char) -> Option<usize> {
    let hits: Vec<usize> = rest.match_indices(q).map(|(i, _)| i).filter(|&i| rest[..i].bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 0).collect();
    for (k, &i) in hits.iter().enumerate() {
        if alnum(rest[i + q.len_utf8()..].chars().next()) {
            continue;
        }
        let opens = |&j: &usize| !alnum(rest[..j].chars().next_back()) && !rest[j + q.len_utf8()..].starts_with(char::is_whitespace);
        if hits.get(k + 1).is_none_or(opens) {
            return Some(i);
        }
    }
    None
}

/// The same after `before`, which ends with the opening quote: one written as `\"` closes at the next `\"`.
pub fn quote_end(before: &str, rest: &str, q: char) -> Option<usize> {
    let mut b = before.chars().rev();
    let escaped = b.next().is_some() && b.next() == Some('\\');
    escaped.then(|| rest.find(&format!("\\{q}"))).flatten().map(|z| z + 1).or_else(|| closing_quote(rest, q))
}

/// Every sign that opens a quoted text, in the languages this app is likely to meet.
pub const OPENING: &str = "\"'`\u{201c}\u{2018}\u{201d}\u{201e}\u{201a}\u{ab}\u{bb}\u{2039}\u{300c}\u{300e}";

/// Where the quote that `q` opened just before `rest` closes. Some pairs close with one of two signs.
pub fn quote_closes(rest: &str, q: char) -> Option<usize> {
    let ends: &[char] = match q {
        '\u{201c}' => &['\u{201d}'],
        '\u{2018}' => &['\u{2019}'],
        '\u{201e}' => &['\u{201c}', '\u{201d}'],
        '\u{201a}' => &['\u{2018}', '\u{2019}'],
        '\u{ab}' => &['\u{bb}'],
        '\u{bb}' => &['\u{ab}'],
        '\u{2039}' => &['\u{203a}'],
        '\u{300c}' => &['\u{300d}'],
        '\u{300e}' => &['\u{300f}'],
        q => return closing_quote(rest, q),
    };
    ends.iter().filter_map(|&e| closing_quote(rest, e)).min()
}

/// The quote the text before a place leaves open (`-o "user=x,` leaves `"`), if any. An apostrophe inside a word
/// opens nothing.
pub fn open_quote(head: &str) -> Option<char> {
    let mut open = None;
    let mut before = None;
    let mut it = head.chars().peekable();
    while let Some(c) = it.next() {
        if matches!(c, '"' | '\'') {
            match open {
                Some(q) if q == c && !alnum(it.peek().copied()) => open = None,
                None if !alnum(before) => open = Some(c),
                _ => {}
            }
        }
        before = Some(c);
    }
    open
}

/// Where the unquoted value at the start of `rest` ends: a space, the quote around the whole pair, or a comma, `;`,
/// `&` or closing bracket that something else follows. A bracket or quote opened inside the value is passed whole.
pub fn value_end(rest: &str, around: Option<char>) -> usize {
    let mut i = 0;
    while let Some(c) = rest[i..].chars().next() {
        let next = i + c.len_utf8();
        let after = &rest[next..];
        let ends = after.is_empty() || after.starts_with(|c: char| c.is_whitespace() || "\"'`.,;:)]}>\\".contains(c));
        match c {
            c if c.is_whitespace() => return i,
            // An escaped space belongs to the value; an escaped quote may close the pair.
            '\\' if after.starts_with(' ') => i = next + 1,
            '\\' if around.is_some_and(|q| after.trim_start_matches('\\').starts_with(q)) => return i,
            c if Some(c) == around && !alnum(after.chars().next()) => return i,
            ',' | ';' | '&' if ends || patterns().pair.is_match(after) => return i,
            ')' | ']' | '}' | '>' if ends => return i,
            '"' | '\'' | '`' => i = closing_quote(after, c).map_or(next, |z| next + z + c.len_utf8()),
            '(' | '[' | '{' | '<' => {
                let close = match c {
                    '(' => ')',
                    '[' => ']',
                    '<' => '>',
                    _ => '}',
                };
                let mut depth = 1;
                let end = after.char_indices().find(|&(_, x)| {
                    depth += i32::from(x == c) - i32::from(x == close);
                    depth == 0
                });
                i = end.map_or(next, |(z, _)| next + z + 1);
            }
            _ => i = next,
        }
    }
    rest.len()
}

/// The next word of `rest` (up to a space), and its plain form: small letters, no punctuation at its ends.
pub fn word(rest: &str) -> (&str, String) {
    let w = &rest[..rest.find(char::is_whitespace).unwrap_or(rest.len())];
    (w, w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase())
}

// ---- secrets ----

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Passwords and the like: may hold spaces.
    Password,
    /// Tokens and keys: one word.
    Token,
    /// `Authorization:` and `Cookie:` lines: everything after the colon.
    Header,
    /// Words that mean other things too (`auth`, `pin`, `pass`): one word, and plain numbers stay.
    Loose,
}

/// What stands before a glued `pass` or `pw` that means a password (`dbpass`, `bindpw`).
const FRONTS: &[&str] = &["db", "user", "root", "my", "admin", "smtp", "imap", "mail", "ftp", "http", "proxy", "login", "ssh", "ssl", "store", "sudo", "wifi", "old", "new", "sql", "mysql", "pg", "vpn", "ca", "cert", "auth", "bind", "ldap", "manager", "owner", "encrypted", "key", "guest", "master", "require", "account", "email"];

/// What kind of secret a key names, or None when it only looks like one (`bypass`, `spin`, `render_pass` is loose).
pub fn kind_of(key: &str) -> Option<Kind> {
    let low = key.trim_matches('-').trim_end_matches(|c: char| c.is_ascii_digit()).to_lowercase();
    let flat: String = low.chars().filter(|c| c.is_alphanumeric()).collect();
    let last = low.rsplit(['_', '-', '.', ' ']).next().unwrap_or("");
    let ends = |list: &[&str]| list.iter().any(|w| flat.ends_with(w));
    if ends(&["password", "passwords", "passwd", "passphrase", "passcode", "keyphrase", "seedphrase", "recoveryphrase", "backupphrase", "secretphrase", "secretword", "secretwords", "seedwords", "recoverywords", "backupwords", "mnemonic", "secretanswer", "securityanswer", "pswd", "passw", "passwort", "kennwort", "wachtwoord", "psk", "pwd", "secret", "secrets", "credential", "credentials", "creds", "motdepasse", "contraseña", "contrasena", "palavrapasse", "lösenord", "losenord", "adgangskode", "passord", "salasana", "пароль", "密码", "密碼", "パスワード"]) || ["pw", "mdp", "senha", "hasło", "haslo", "heslo", "parola", "clave", "jelszó", "jelszo"].contains(&last) || flat.strip_suffix("pw").is_some_and(|f| FRONTS.iter().any(|x| f.ends_with(x))) {
        Some(Kind::Password)
    } else if ends(&["authorization", "cookie", "cookies"]) {
        Some(Kind::Header)
    } else if ends(&["token", "tokens", "key", "keys"]) {
        Some(Kind::Token)
    } else if let Some(front) = flat.strip_suffix("pass") {
        (last == "pass" || FRONTS.iter().any(|f| front.ends_with(f))).then_some(Kind::Loose)
    } else if last == "auth" || ["oauth", "basicauth", "proxyauth", "httpauth"].contains(&flat.as_str()) {
        Some(Kind::Loose)
    } else {
        (["pin", "otp"].contains(&last) || ends(&["pincode", "otpcode", "verificationcode", "timecode"])).then_some(Kind::Loose)
    }
}

/// First words that report how something went: what follows `password:` or `auth:` is then a sentence, not a secret.
pub const STATUS: &[&str] = &[
    "success", "successful", "successfully", "succeeded", "failed", "failure", "failing", "error", "denied", "refused", "rejected", "accepted", "granted", "required", "expired", "invalid", "incorrect", "wrong", "missing", "unset", "undefined", "null", "none", "nil", "true", "false", "enabled", "disabled",
    "unknown", "unavailable", "unsupported", "unexpected", "unauthorized", "timeout", "cancelled", "canceled", "aborted", "interrupted", "authentication", "chauthtok", "setcred", "eof", "bad", "ok", "yes", "no", "n/a",
];
/// The same as whole beginnings: the system's own error sentences and the usual ways to say that nothing was given.
const SENTENCES: &[&str] = &[
    "no such ", "not found", "not set", "not provided", "not given", "not required", "not supplied", "not available", "not valid", "not allowed", "not correct", "not supported", "not configured", "not accepted", "not permitted", "not authorized", "not needed", "not a ", "no route ", "no space ", "no data ",
    "permission denied", "access denied", "operation ", "connection refused", "connection reset", "connection timed", "timed out", "timer expired", "input/output error", "resource temporarily", "resource busy", "device or resource", "protocol error", "broken pipe", "end of file", "read-only file", "user cancel", "authentication fail", "required key not",
];
/// The same for words that are not passwords themselves.
const LOOSE_SENTENCES: &[&str] = &["cannot ", "can't ", "could not ", "couldn't ", "unable to ", "failed to ", "does not ", "doesn't ", "did not ", "is ", "was ", "must ", "has ", "will ", "too ", "using ", "checking ", "starting ", "waiting ", "started"];

/// Sentences about a password that no password starts with.
const RULES: &[&str] = &[
    "must be at least", "must be between", "must be longer", "must be different", "must be changed", "must contain", "must have at least", "must not ", "should be at least", "should contain", "cannot be empty", "cannot be blank", "cannot be the same", "can't be empty", "too short", "too long", "too weak", "do not match", "don't match", "did not match", "must match", "too simple", "too common", "prompt shown", "prompt hidden", "prompt closed",
    "prompt cancel", "prompt dismissed", "prompt timed", "prompt not", "prompt failed", "no backend", "no keyring", "no password", "no passphrase", "no secret", "no token", "no credentials", "no response", "no reply", "no agent", "no answer from", "no entry found", "no matching ", "no tty", "no terminal", "no value given", "no longer valid", "no key found", "no provider",
    "executable file not found", "command not found", "authentication token", "all authentication tokens", "password unchanged", "password updated", "password changed", "password expired", "password for ", "incorrect password", "wrong password", "invalid password", "bad password", "unknown user", "invalid credentials", "wrong passphrase", "authentication required", "error code", "error reading", "error opening", "error while", "failed with ", "bad decrypt",
];

/// Whether the text after a secret word reports something instead of holding the secret.
pub fn harmless(rest: &str, kind: Kind, tight: bool) -> bool {
    let low = rest.trim_start_matches(['(', '"', '\'']).to_lowercase();
    let (_, first) = word(&low);
    let after = &low[value_end(&low, None)..];
    // The first word is all there is, or something else starts after it.
    let alone = after.trim().is_empty() || after.starts_with([',', ';', ')', ']', '}', '&']) || after.starts_with(" (") || after.starts_with(" [") || patterns().pair.is_match(after);
    // A pair written without a space (`password=none`) is a setting: only words that say "nothing here" stay.
    if tight && kind == Kind::Password {
        return alone && ["null", "none", "nil", "undefined", "unset", "true", "false", "yes", "no", "required"].contains(&first.as_str());
    }
    let sentence = |list: &[&str]| list.iter().any(|s| low.starts_with(s));
    if ["ok", "yes", "no", "none", "null", "nil", "true", "false", "bad", "n/a"].contains(&first.as_str()) && !sentence(RULES) {
        // Short words can start a password of several words.
        return kind != Kind::Password || alone || sentence(SENTENCES);
    }
    // So can the others: with a password they report something only on their own, or before the words that go with them.
    let status = STATUS.contains(&first.as_str()) && (kind != Kind::Password || alone || told_on(after));
    status || sentence(SENTENCES) || sentence(RULES) || (kind != Kind::Password && sentence(LOOSE_SENTENCES))
}

/// Whether what follows a status word goes on about it: `for user x`, `by server`, `to read the file`.
fn told_on(after: &str) -> bool {
    const WITH: &[&str] = &["for user", "for account", "for root", "for the ", "by server", "by the server", "by user", "by root", "by policy", "by remote", "by peer", "by pam", "from server", "while reading", "while asking", "after timeout", "in config", "in file", "at login"];
    const DO: &[&str] = &["read", "get", "set", "open", "store", "load", "decrypt", "verify", "update", "change", "parse", "retrieve", "query", "save", "fetch", "unlock", "authenticate", "match", "connect", "create", "write", "find", "start", "validate", "obtain", "look"];
    let after = after.trim_start();
    WITH.iter().any(|w| after.starts_with(w)) || after.strip_prefix("to ").is_some_and(|a| DO.contains(&word(a).1.as_str()))
}

/// A value that says nothing: what the log grouping or this scrubber put in, or a row of stars.
pub fn empty_value(v: &str) -> bool {
    let v = v.trim();
    v.is_empty() || matches!(v, "<n>" | "<hex>" | "<id>" | "<addr>" | "<time>" | "(null)") || (v.starts_with('[') && v.ends_with("removed]")) || v.chars().all(|c| c == '*' || c == '\u{2022}')
}

/// Words after which the value of several words is over: the line says what became of it.
pub const OVER: &[&str] = &["rejected", "failed", "fails", "failure", "denied", "refused", "incorrect", "invalid", "accepted", "expired", "mismatch", "error", "errors",
    // the same in Dutch, German, French and Spanish
    "geweigerd", "afgewezen", "afgekeurd", "mislukt", "onjuist", "ongeldig", "verkeerd", "verlopen", "geaccepteerd", "opgeslagen", "gewijzigd", "abgelehnt", "verweigert", "zurückgewiesen", "falsch", "ungültig", "abgelaufen", "fehlgeschlagen", "akzeptiert", "gespeichert", "geändert", "refusé", "rejeté", "incorrecte", "invalide", "expiré", "échoué", "accepté", "enregistré", "modifié", "rechazada", "denegada", "incorrecta", "inválida", "caducada", "aceptada", "guardada", "cambiada"];

/// How much of `rest` (which starts right after a value) still belongs to a password of several words.
pub fn more_words(rest: &str, around: Option<char>) -> usize {
    let mut at = 0;
    loop {
        // A comma or `&` with a space after it may be part of it too, unless the next setting follows.
        if let Some(w) = rest[at..].strip_prefix(',').filter(|w| w.starts_with(' ') && !patterns().pair.is_match(w)) {
            at = rest.len() - w.len();
        }
        if rest[at..].starts_with(" & ") {
            at += 2;
        }
        let gap = rest[at..].len() - rest[at..].trim_start().len();
        let tail = &rest[at + gap..];
        let (raw, plain) = word(tail);
        let second = word(tail[raw.len()..].trim_start()).1;
        let sentence = (plain == "for" && ["user", "account", "root"].contains(&second.as_str())) || (plain == "from" && (["user", "host"].contains(&second.as_str()) || second.starts_with(|c: char| c.is_ascii_digit())));
        if gap == 0 || raw.is_empty() || sentence || OVER.contains(&plain.as_str()) || raw.starts_with(|c: char| "-/\\([{<>|&;\"'~$#=".contains(c)) || patterns().pair.is_match(raw) {
            return at;
        }
        let n = value_end(tail, around);
        if n == 0 {
            return at;
        }
        at += gap + n;
    }
}

/// The part of `rest` to replace after a secret word (start and end), or None when there is nothing to hide.
/// `head` is the line before the word; `tight` when the pair is written without a space.
pub fn secret_span(head: &str, rest: &str, kind: Kind, tight: bool, shell: bool) -> Option<(usize, usize)> {
    if let Some(c) = patterns().opener.captures(rest) {
        let q = c[2].chars().next()?;
        let from = c[0].len();
        let end = if c[1].is_empty() { quote_closes(&rest[from..], q) } else { rest[from..].find(&format!("{}{q}", &c[1])) };
        let end = end.map_or(rest.len(), |z| from + z);
        let v = &rest[from..end];
        return (!empty_value(v) && !(kind == Kind::Loose && harmless(v, kind, false))).then_some((from, end));
    }
    let around = open_quote(head);
    let mut end = value_end(rest, around);
    // `"DB_PASS=x y"`: the quotes hold this one setting, whole.
    if let Some(z) = around.filter(|q| shell && head.ends_with(*q)).and_then(|q| closing_quote(rest, q)) {
        end = z;
    }
    let v = &rest[..end];
    if empty_value(v) || harmless(rest, kind, tight) {
        return None;
    }
    let digits = v.bytes().all(|b| b.is_ascii_digit());
    if matches!(kind, Kind::Loose | Kind::Token) && ((digits && v.len() <= 3) || v.starts_with("0x")) {
        return None;
    }
    // `Bearer x`, `Basic x`: the word after the scheme is the secret; what Digest lists goes whole.
    let scheme = v.to_lowercase();
    if ["basic", "bearer", "digest", "negotiate", "ntlm", "token", "apikey"].contains(&scheme.as_str()) {
        let gap = rest[end..].len() - rest[end..].trim_start().len();
        let listed = scheme == "digest" && patterns().pair.is_match(&rest[end..]);
        end += gap + if listed { around.and_then(|q| closing_quote(&rest[end + gap..], q)).unwrap_or(rest.len() - end - gap) } else { value_end(&rest[end + gap..], around) };
    }
    match kind {
        Kind::Header if !tight => return Some((0, around.and_then(|q| closing_quote(rest, q)).unwrap_or(rest.len()))),
        Kind::Header => {
            // `cookie=a=1; b=2`
            while let Some(m) = rest[end..].strip_prefix("; ").filter(|m| m.contains('=') && patterns().pair.is_match(m)) {
                end += 2 + value_end(m, around);
            }
        }
        Kind::Password if !shell => end += more_words(&rest[end..], around),
        _ => {}
    }
    Some((0, end))
}

/// Runs `find` along the line: it gets the line and a place to look from, and answers with the bytes to replace, or
/// with where to look next.
pub fn replace_along(l: &str, with: &str, mut find: impl FnMut(&str, usize) -> Option<Result<(usize, usize), usize>>) -> String {
    let mut out = String::with_capacity(l.len());
    let (mut last, mut at) = (0, 0);
    while at <= l.len() {
        match find(l, at) {
            None => break,
            Some(Ok((a, z))) if a >= last && z > a => {
                out.push_str(&l[last..a]);
                out.push_str(with);
                last = z;
                at = z;
            }
            Some(Ok((_, z))) | Some(Err(z)) => at = if z > at { z } else { at + l[at..].chars().next().map_or(1, char::len_utf8) },
        }
    }
    out.push_str(&l[last..]);
    out
}

pub fn cut_secrets(l: &str) -> String {
    let p = patterns();
    // `password=...`, `"token": "..."`, `X-Api-Key: ...`, also in web addresses.
    let t = replace_along(l, REMOVED, |l, at| {
        let c = p.key.captures_at(l, at)?;
        let (all, key) = (c.get(0)?, c.get(1)?);
        let next = Err(all.end());
        let head = &l[..key.start()];
        let Some(kind) = kind_of(key.as_str()) else { return Some(next) };
        // `no secrets: ...`, `unexpected token: ...` say that there is none.
        let before = head.trim_end_matches(['"', '\'', '(', '\\', ' ']).rsplit(|c: char| !c.is_alphanumeric()).next().unwrap_or("").to_lowercase();
        if ["no", "missing", "without", "empty"].contains(&before.as_str()) || (kind == Kind::Token && ["unexpected", "expected", "illegal"].contains(&before.as_str())) {
            return Some(next);
        }
        let rest = &l[all.end()..];
        let sep = &l[key.end()..all.end()];
        // `Auth::ERROR_INTERNAL` is a name in a program; `Auth: sddm-helper exited with 1` names the program itself.
        if kind == Kind::Loose && (rest.starts_with(':') || rest.starts_with("sddm-helper ")) {
            return Some(next);
        }
        // `"docker-credential-pass": executable file not found`, `gdm-password: ...` name programs.
        const PROGRAMS: &[&str] = &["docker-credential-", "git-credential", "gdm-", "systemd-ask-", "ssh-ask", "ksshask", "x11-ssh-ask", "pinentry"];
        if sep != "=" && PROGRAMS.iter().any(|w| key.as_str().starts_with(w)) {
            return Some(next);
        }
        // `pam_unix(gdm-password:auth): ...` names a login step.
        if sep == ":" && ["auth)", "account)", "session)", "password)", "chauthtok)", "setcred)"].iter().any(|w| rest.starts_with(w)) {
            return Some(next);
        }
        // `tokens: 1500` is a count.
        if key.as_str().to_lowercase().ends_with("tokens") && word(rest).1.bytes().all(|b| b.is_ascii_digit()) {
            return Some(next);
        }
        let tight = !sep.contains([' ', '\t']) && !sep.ends_with([':', '：']);
        // `PGPASSWORD=x psql ...` and `?password=x`: in a shell and in a web address the value is one word.
        let shell = tight && (head.ends_with(['?', '&']) || !key.as_str().contains(char::is_lowercase));
        Some(match secret_span(head, rest, kind, tight, shell) {
            Some((a, z)) => Ok((all.end() + a, all.end() + z)),
            None => next,
        })
    });
    // `--password hunter2`
    let t = replace_along(&t, REMOVED, |l, at| {
        let c = p.option.captures_at(l, at)?;
        let (all, key) = (c.get(0)?, c.get(1)?);
        let (name, rest) = (key.as_str().trim_start_matches('-').to_lowercase(), &l[all.end()..]);
        let flag = ["no-", "ask-", "prompt-", "with-", "use-"].iter().any(|f| name.starts_with(f));
        let prose = ["is", "was", "and", "or", "option", "requires", "must", "needs", "has", "cannot", "given", "not", "to", "for", "in", "if", "which", "when", "this", "it", "so", "but", "that", "the", "then", "see", "are", "from", "on", "as", "with", "flag", "argument", "arguments", "instead", "should", "may", "can", "will"].contains(&word(rest).1.as_str());
        if flag || prose || rest.starts_with('-') || (kind_of(&name).is_none() && !["command", "cmd", "eval"].iter().any(|e| name.ends_with(e))) {
            return Some(Err(all.end()));
        }
        Some(one_value(l, all.end()))
    });
    // `-u user:password`, `--user=user:password`
    let t = replace_along(&t, REMOVED, |l, at| {
        let from = p.login.find_at(l, at)?.end();
        Some(match one_value(l, from) {
            Ok((a, z)) if login_pair(&l[a..z]) => Ok((a, z)),
            _ => Err(from),
        })
    });
    let t = replace_along(&t, REMOVED, |l, at| {
        let m = p.glued_login.captures_at(l, at)?.get(1)?;
        Some(if login_pair(m.as_str()) { Ok((m.start(), m.end())) } else { Err(m.end()) })
    });
    // `mysql -psecret`, `sshpass -p secret`, `nmcli ... password secret`
    let t = p.by_program.iter().fold(t, |t, re| replace_along(&t, REMOVED, |l, at| {
        let m = re.find_at(l, at)?;
        if m.as_str().starts_with("wpa_passphrase") {
            return Some(Ok((m.end(), l.len())));
        }
        Some(if l[m.end()..].starts_with(char::is_whitespace) { Err(m.end()) } else { one_value(l, m.end()) })
    }));
    // `the password is hunter2`, `with password 'hunter2'`, `credentials maren:hunter2`
    let t = replace_along(&t, REMOVED, |l, at| {
        let c = p.said.captures_at(l, at)?;
        let (all, name) = (c.get(0)?, c[1].to_lowercase());
        let (rest, next) = (&l[all.end()..], Err(all.end()));
        let before = word(l[..all.start()].rsplit(' ').find(|w| !w.is_empty()).unwrap_or("")).1;
        if ["unexpected", "expected", "illegal"].contains(&before.as_str()) {
            return Some(next);
        }
        let Ok((a, z)) = one_value(l, all.end()) else { return Some(next) };
        let v = &l[a..z];
        let quoted = p.opener.is_match(rest) && name != "pin";
        let mixed = v.len() >= 4 && !v.starts_with("0x") && !v.starts_with(['[', '<', '(']) && (v.bytes().any(|b| b.is_ascii_digit()) || v.contains(['!', '@', '$', '%', '^', '&', '*', '#']));
        let code = (name.starts_with("pass") || name == "psk" || c.get(2).is_some()) && mixed;
        let code = code || (c.get(2).is_some() && (name.starts_with("pass") || name == "psk") && ends_the_sentence(rest));
        let pair = name.starts_with("credential") && login_pair(v);
        Some(if quoted || code || pair { Ok((a, z)) } else { next })
    });
    // `password for maren: hunter2`, `password for maren is hunter2`
    let t = replace_along(&t, REMOVED, |l, at| {
        let c = p.whose.captures_at(l, at)?;
        let from = c.get(0)?.end();
        let rest = &l[from..];
        if c.get(1).is_some() {
            return Some(match one_value(l, from) {
                Ok(v) if p.opener.is_match(rest) || ends_the_sentence(rest) || l[v.0..v.1].bytes().any(|b| b.is_ascii_digit()) => Ok(v),
                _ => Err(from),
            });
        }
        Some(secret_span(&l[..from], rest, Kind::Password, false, false).map_or(Err(from), |(a, z)| Ok((from + a, from + z))))
    });
    // `DB_PASSWORD hunter2`
    let t = replace_along(&t, REMOVED, |l, at| {
        let from = p.setting.find_at(l, at)?.end();
        let rest = &l[from..];
        Some(match one_value(l, from) {
            Ok(v) if p.opener.is_match(rest) || ends_the_sentence(rest) || l[v.0..v.1].bytes().any(|b| b.is_ascii_digit()) => Ok(v),
            _ => Err(from),
        })
    });
    // `<password>hunter2</password>`
    replace_along(&t, REMOVED, |l, at| {
        let c = p.element.captures_at(l, at)?;
        let v = c.get(2)?;
        Some(if kind_of(&c[1]).is_some() && !empty_value(v.as_str()) { Ok((v.start(), v.end())) } else { Err(v.end()) })
    })
}

/// Whether `rest`, after `the password is`, is one last word that does not say how the password is (`wrong`, `empty`).
fn ends_the_sentence(rest: &str) -> bool {
    const HOW: &[&str] = &[
        "empty", "short", "long", "weak", "strong", "correct", "good", "right", "set", "changed", "unchanged", "needed", "optional", "saved", "stored", "locked", "active", "blank", "valid", "ready", "there", "present", "absent", "used", "unused", "kept", "hidden", "encrypted", "visible", "allowed", "given", "provided",
        "updated", "removed", "cleared", "requested", "not", "too", "found", "variable", "file", "field", "environment", "option", "setting", "read",
    ];
    let (raw, plain) = word(rest);
    let last = rest[raw.len()..].trim().is_empty() || raw.ends_with(['.', ',', ';']);
    last && !plain.is_empty() && !HOW.contains(&plain.as_str()) && !STATUS.contains(&plain.as_str())
}

/// The single word or quoted text at `from`.
pub fn one_value(l: &str, from: usize) -> Result<(usize, usize), usize> {
    let rest = &l[from..];
    let (a, z) = match patterns().opener.captures(rest) {
        Some(c) => {
            let q = c[2].chars().next().unwrap_or('"');
            (c[0].len(), quote_closes(&rest[c[0].len()..], q).map_or(rest.len(), |z| c[0].len() + z))
        }
        None => (0, value_end(rest, open_quote(&l[..from]))),
    };
    if empty_value(&rest[a..z]) { Err(from + z) } else { Ok((from + a, from + z)) }
}

/// `user:password`: two sides, not a web address, a time or a pair of account numbers.
pub fn login_pair(v: &str) -> bool {
    let Some((a, b)) = v.split_once(':') else { return false };
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit() || b == b':');
    !a.is_empty() && !b.is_empty() && !b.starts_with("//") && !(digits(a) && digits(b)) && !(a.starts_with("20") && b.starts_with(|c: char| c.is_ascii_digit()))
}

/// Tokens that say what they are: `Bearer <token>` outside an `Authorization:` line, and the keys of well-known
/// services by their first letters. Runs last, so a code the other rules know keeps their word.
pub fn cut_tokens(text: &str) -> String {
    let p = patterns();
    let t = p.service_key.replace_all(text, REMOVED);
    let t = p.bearer_rest.replace_all(&t, "$1");
    let t = p.scheme.replace_all(&t, |c: &regex::Captures| {
        let v = &c[2];
        let code = v.ends_with('=') || (v.bytes().any(|b| b.is_ascii_digit()) && v.bytes().any(|b| b.is_ascii_alphabetic()) && !v.contains('.') && !v.starts_with('/'));
        if code { format!("{}{REMOVED}", &c[1]) } else { c[0].to_string() }
    });
    p.bearer
        .replace_all(&t, |c: &regex::Captures| {
            let v = &c[2];
            let code = v.len() >= 16 || v.bytes().any(|b| b.is_ascii_digit() || b.is_ascii_uppercase());
            if code { format!("{}{REMOVED}", &c[1]) } else { c[0].to_string() }
        })
        .into_owned()
}

/// `after`, which is what other rules left of `line`, without what stands in a private key, and whether the key goes on
/// in the next line. `inside`: it began in a line before this one.
pub fn cut_key(line: &str, after: &str, inside: bool) -> (String, bool) {
    let block = &patterns().key_block;
    if let Some(c) = block.captures_iter(line).last() {
        let t = block.replace_all(after, |c: &regex::Captures| if c[2].is_empty() { c[0].to_string() } else { format!("{}{REMOVED}{}", &c[1], &c[3]) });
        return (t.into_owned(), c[3].is_empty());
    }
    if !inside || line.trim().is_empty() {
        return (after.to_string(), inside);
    }
    match line.find("-----END") {
        Some(0) => (after.to_string(), false),
        Some(_) => (format!("{REMOVED}{}", after.find("-----END").map_or("", |i| &after[i..])), false),
        None => (REMOVED.to_string(), true),
    }
}

// ---- commands ----

/// The program of a command line and whether anything follows it. A space in the program's own path is written `\ `.
fn program(cmd: &str) -> (&str, bool) {
    let mut before = ' ';
    let end = cmd.char_indices().find(|&(_, c)| {
        let stop = c.is_whitespace() && before != '\\';
        before = c;
        stop
    });
    let end = end.map_or(cmd.len(), |(i, _)| i);
    (&cmd[..end], !cmd[end..].trim().is_empty())
}

fn without_arguments(cmd: &str) -> String {
    match program(cmd) {
        (p, true) => format!("{p} {ARGUMENTS}"),
        (p, false) => p.to_string(),
    }
}

/// Lines of sudo, doas, pkexec, polkit, cron and the audit log hold whole commands: the program stays, what it was
/// given goes, and so does the folder it was started in.
fn cut_commands(l: &str) -> String {
    let p = patterns();
    let mut t = l.to_string();
    if p.command.is_match(&t) || t.contains("(command continued)") {
        t = p.log_user.replace(&t, "${1}user$3").into_owned();
        t = p.env.replace(&t, format!("${{1}}{REMOVED}$2")).into_owned();
    }
    if let Some(m) = p.command.find(&t) {
        let (head, rest) = t.split_at(m.end());
        // pkexec writes `[COMMAND=...]`.
        let end = if head.ends_with("[COMMAND=") { rest.rfind(']').unwrap_or(rest.len()) } else { rest.len() };
        t = format!("{head}{}{}", without_arguments(&rest[..end]), &rest[end..]);
    }
    t = replace_along(&t, PATH, |l, at| {
        let m = p.work_dir.find_at(l, at)?;
        let from = m.end() - 1;
        let rest = &l[from..];
        let end = if l[..m.start()].ends_with('[') { rest.find(']') } else { rest.find(" ; ") };
        let end = end.unwrap_or_else(|| value_end(rest, None) + more_words(&rest[value_end(rest, None)..], None));
        Some(Ok((from, from + end)))
    });
    let args = |c: &regex::Captures, a: usize, b: usize| format!("{}{}", &c[a], without_arguments(&format!("{}{}", &c[a + 1], &c[b])));
    t = p.continued.replace(&t, format!("$1 {ARGUMENTS}")).into_owned();
    t = p.doas_ran.replace(&t, |c: &regex::Captures| format!("{}{}{PATH}", args(c, 1, 3), &c[4])).into_owned();
    t = p.doas_no.replace(&t, |c: &regex::Captures| args(c, 1, 3)).into_owned();
    t = p.subject.replace_all(&t, |c: &regex::Captures| format!("{}{}{}", &c[1], without_arguments(&c[2]), &c[3])).into_owned();
    t = p.run_unit.replace(&t, |c: &regex::Captures| args(c, 1, 3)).into_owned();
    t = p.cron.replace(&t, |c: &regex::Captures| format!("{}{}", args(c, 1, 3), &c[4])).into_owned();
    t = p.execve.replace(&t, format!("$1 {ARGUMENTS}")).into_owned();
    p.proctitle.replace(&t, format!("${{1}}{REMOVED}")).into_owned()
}

// ---- paths inside a drive ----

/// The system folders a path inside a drive may start with, and what may follow and still say nothing private.
const ROOTS: &[&str] = &["usr", "etc", "var", "opt", "boot", "lib", "lib64", "bin", "sbin", "efi"];
const SECOND: &[&str] = &["lib", "lib32", "lib64", "bin", "sbin", "share", "local", "include", "log", "cache", "spool", "tmp"];
const THIRD: &[&str] = &["flatpak", "pacman", "dpkg", "rpm", "systemd", "docker", "containers", "containerd", "snapd", "libvirt", "machines", "portables"];

/// Btrfs names a damaged file by its path from the top of the drive, `(path: maren/Documents/Tax 2026.pdf)`: only a
/// system folder at its start stays. The path may hold spaces and brackets, so it ends at the line's last bracket.
fn cut_inner_paths(l: &str) -> String {
    const START: &str = "(path: ";
    let Some(at) = l.find(START) else { return l.to_string() };
    let (head, rest) = l.split_at(at + START.len());
    let end = rest.rfind(')').unwrap_or(rest.len());
    let path = &rest[..end];
    if empty_value(path) {
        return l.to_string();
    }
    let lead = if path.starts_with("@/") { "@/" } else if path.starts_with('/') { "/" } else { "" };
    let parts: Vec<&str> = path[lead.len()..].split('/').collect();
    let mut keep = 0;
    if ROOTS.contains(&parts[0]) {
        keep = 1;
        if parts.get(1).is_some_and(|p| SECOND.contains(p)) && parts[0] != "etc" {
            keep = 2;
            if parts[..2] == ["var", "lib"] && parts.get(2).is_some_and(|p| THIRD.contains(p)) {
                keep = 3;
            }
        }
    }
    let shown = match keep {
        0 => PATH.to_string(),
        k if k == parts.len() => path.to_string(),
        k => format!("{lead}{}/…", parts[..k].join("/")),
    };
    format!("{head}{shown}{}", &rest[end..])
}

// ---- network shares ----

/// Where a share's name ends: its closing quote, or the word that ends it. A folder name with spaces goes on over
/// words that start with a capital or a digit, or that hold a slash.
fn share_end(l: &str, from: usize, start: usize) -> usize {
    let before = l[..start].chars().next_back();
    if let Some(q) = before.filter(|c| matches!(c, '"' | '\'')) {
        return closing_quote(&l[from..], q).map_or(l.len(), |z| from + z);
    }
    let word_end = |s: &str| {
        let z = s.find(|c: char| c.is_whitespace() || "'\"),;]>".contains(c)).unwrap_or(s.len());
        // A colon at the end belongs to the sentence.
        z - usize::from(s[..z].ends_with(':'))
    };
    let mut end = from + word_end(&l[from..]);
    // A server on its own (`\\\\nas`) has no folder name that could go on.
    let folder = l[start..end].trim_start_matches(['/', '\\']).contains(['/', '\\']);
    while let Some(w) = l[end..].strip_prefix(' ').filter(|_| folder) {
        let n = word_end(w);
        if n == 0 || !(w.starts_with(|c: char| c.is_uppercase() || c.is_ascii_digit()) || (!w.starts_with('/') && w[..n].contains(['/', '\\']))) {
            break;
        }
        end += 1 + n;
    }
    end
}

/// Words before a colon that are no computer's name.
const NOT_SERVERS: &[&str] = &["file", "unix", "path", "exe", "cwd", "dir", "root", "from", "to", "in", "at", "on", "error", "warning", "note", "info", "config", "home", "command", "cmd", "source", "target", "device", "socket", "bus", "local", "stdin", "stdout", "stderr", "folder", "open", "read", "write", "loading"];

/// Whether what follows an `@` is no computer's name: a systemd unit, a console, a version, a number, an address in
/// memory (`getty@tty1`, `user@1000.service`, `memcpy@GLIBC_2.14`, `serial@fe001000`).
fn no_computer(host: &str) -> bool {
    const UNITS: &[&str] = &[".service", ".socket", ".mount", ".device", ".timer", ".path", ".scope", ".slice", ".target", ".swap", ".automount"];
    let version = host.trim_start_matches('v').bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'x'));
    let hex = host.len() >= 3 && host.trim_start_matches("0x").bytes().all(|b| b.is_ascii_hexdigit()) && host.bytes().any(|b| b.is_ascii_digit());
    let ip = host.split('.').count() == 4;
    let sum = ["sha256", "sha512", "sha1", "md5", "blake3"].contains(&host);
    (version && !ip) || hex || sum || host.starts_with("tty") || UNITS.iter().any(|u| host.ends_with(u)) || ["GLIBC", "GCC_", "CXXABI", "OPENSSL", "LIB"].iter().any(|v| host.starts_with(v))
}

fn cut_shares(l: &str) -> String {
    let p = patterns();
    let mut t = p.share_server.replace_all(l, format!("$1{NAME}$3")).into_owned();
    t = replace_along(&t, SHARE, |l, at| {
        let m = p.share_url.find_at(l, at)?;
        // `smb://anna;WORK:pass@nas/x`: the login goes whole, whatever signs it holds.
        let run = &l[m.end()..];
        let login = run[..run.find(|c: char| c.is_whitespace() || c == '"').unwrap_or(run.len())].rfind('@').map_or(0, |i| i + 1);
        Some(Ok((m.start(), share_end(l, m.end() + login, m.start()))))
    });
    for re in [&p.share_slash, &p.share_back] {
        t = replace_along(&t, SHARE, |l, at| {
            let m = re.captures_at(l, at)?.get(1)?;
            Some(Ok((m.start(), share_end(l, m.end(), m.start()))))
        });
    }
    // `petra@holt-nas:backup/x`, `sftp:petra@holt-nas:/volume1`, and the login on its own.
    t = replace_along(&t, SHARE, |l, at| {
        let c = p.share_login.captures_at(l, at)?;
        let (all, host, path) = (c.get(1)?, c.get(3)?.as_str(), c.get(4)?);
        Some(if no_computer(host) { Err(path.start()) } else { Ok((all.start(), share_end(l, path.start(), all.start()))) })
    });
    // `nas::films/x`, `nas:backup/x` on a line about copying or shares.
    if p.share_words.is_match(&t) {
        t = replace_along(&t, SHARE, |l, at| {
            let c = p.share_rel.captures_at(l, at)?;
            let all = c.get(1)?;
            Some(if NOT_SERVERS.contains(&c[2].to_lowercase().as_str()) { Err(all.end()) } else { Ok((all.start(), share_end(l, all.end(), all.start()))) })
        });
    }
    t = replace_along(&t, ADDRESS, |l, at| {
        let c = p.login_at.captures_at(l, at)?;
        let (all, host) = (c.get(1)?, c.get(2)?.as_str().trim_end_matches(['.', '-']));
        // Who built the kernel is no secret of this PC.
        if l.contains("Linux version ") {
            return None;
        }
        // An address with a dot is an e-mail address, which has its own rule.
        let mail = host.rsplit_once('.').is_some_and(|(_, t)| t.len() >= 2 && t.bytes().all(|b| b.is_ascii_alphabetic()));
        Some(if mail || no_computer(host) || l[all.end()..].starts_with(['@', '/', '\\']) { Err(all.end()) } else { Ok((all.start(), all.end() - (c[2].len() - host.len()))) })
    });
    // `nas:/export/films`. `error:/usr/x` and `unix:/run/x` have the same shape: a system folder or a word that is no
    // computer's name counts only on a line about shares or mounts.
    const SYSTEM: &[&str] = &["/usr", "/etc", "/bin", "/sbin", "/lib", "/lib64", "/proc", "/sys", "/dev", "/run", "/tmp", "/var", "/boot", "/opt"];
    replace_along(&t, SHARE, |l, at| {
        let c = p.share_nfs.captures_at(l, at)?;
        let (all, server, path) = (c.get(1)?, c.get(2)?.as_str(), c.get(3)?.as_str());
        let system = SYSTEM.iter().any(|s| path.strip_prefix(s).is_some_and(|r| r.is_empty() || r.starts_with('/')));
        if server.len() < 2 || NOT_SERVERS.contains(&server.to_lowercase().as_str()) || (system && !p.share_words.is_match(l)) {
            return Some(Err(all.end()));
        }
        Some(Ok((all.start(), share_end(l, all.end(), all.start()))))
    })
}

// ---- network names ----

/// Programs whose lines are about networks, whatever the line itself says.
fn network_source(source: &str) -> bool {
    let s = source.to_lowercase();
    ["networkmanager", "nm-", "wpa_supplicant", "iwd", "iwctl", "connman", "netctl", "wicked", "dhcpcd"].iter().any(|n| s.starts_with(n))
}

/// Ordinary words after "network", "connection", "connected to", ...: anything else there is taken for a name.
const NOT_NAMES: &[&str] = &[
    "a", "about", "access", "activated", "activating", "activation", "active", "address", "addresses", "after", "again", "already", "an", "and", "any", "as", "at", "attempt", "attempts", "available", "backend", "bssid", "because", "been", "before", "broken", "bus", "but", "by", "can", "cannot", "change", "changed", "check",
    "modemmanager", "networkmanager", "client", "closed", "completed", "config", "configuration", "connection", "connections", "connectivity", "could", "count", "daemon", "deactivated", "device", "devices", "did", "disabled", "disconnected", "does", "down", "driver", "due", "enabled", "essid", "error", "established", "event", "exists", "failed", "failure", "file", "for", "from",
    "got", "had", "has", "have", "host", "id", "in", "information", "interface", "interfaces", "internet", "into", "is", "it", "layer", "limited", "link", "list", "lost", "management", "manager", "mode", "monitor", "name", "namespace", "network", "networks", "no", "not", "now", "of", "on", "online", "or", "point", "problem", "process",
    "profile", "quality", "reached", "ready", "refused", "request", "reset", "router", "scan", "server", "service", "services", "settings", "setup", "socket", "ssid", "stack", "started", "state", "status", "stopped", "succeeded", "successful", "system", "target", "that", "the",
    "terminated", "this", "time", "timed", "timeout", "to", "traffic", "type", "unavailable", "unreachable", "until", "up", "update", "updated", "using", "uuid", "via", "was", "watchdog", "while", "will", "with"];

pub fn cut_network_names(l: &str, source: &str) -> String {
    let p = patterns();
    let mut t = p.connman.replace_all(l, format!("wifi_{NAME}$1")).into_owned();
    t = p.net_file.replace_all(&t, |c: &regex::Captures| {
        let end = c.get(2).map_or_else(|| c[0].chars().next_back().filter(|q| matches!(q, '"' | '\'')).map_or(String::new(), String::from), |m| m.as_str().to_string());
        format!("{}{NAME}{end}", &c[1])
    }).into_owned();
    t = p.netctl.replace_all(&t, format!("${{1}}{NAME}$2")).into_owned();
    // The address of an access point with its name in brackets behind it.
    t = p.after_mac.replace_all(&t, |c: &regex::Captures| {
        let own = ["try", "reason", "status", "ssid", "by", "freq", "local", "capab", "aid", "no", "signal", "rssi", "channel"].iter().any(|w| c[2].to_lowercase().starts_with(w));
        let own = own || c[2].split(' ').all(|w| ordinary(&w.to_lowercase()));
        if own { c[0].to_string() } else { format!("{}{NAME})", &c[1]) }
    }).into_owned();
    let known = p.net_known.is_match(&t);
    // Bluetooth devices are often called after their owner; the rest of such lines is no network's.
    let from = source.to_lowercase();
    let paired = from.starts_with("blue") || from.contains("kdeconnect") || t.contains("luetooth:");
    if paired && !known {
        let t = replace_along(&t, NAME, |l, at| {
            let m = p.device_quoted.captures_at(l, at)?.get(1)?;
            let v = m.as_str();
            Some(if address(v) || v.starts_with('/') || v.split(' ').all(|w| ordinary(&word(w).1)) { Err(m.end()) } else { Ok((m.start(), m.end())) })
        });
        // `connected to device petra buds`; without `to` only a word with a capital is a name.
        let t = names_after(&t, &p.after_device, |lead, name| !lead.starts_with(['d', 'D']) || name.starts_with(char::is_uppercase));
        return cut_names_after_words(&t);
    }
    if !known && !network_source(source) && !p.net_shape.is_match(&t) {
        return t;
    }
    let out = cut_quoted_names(&t, known);
    let t = p.ssid.replace_all(&out, format!("${{1}}{NAME}")).into_owned();
    let t = p.id_str.replace_all(&t, format!("${{1}}{NAME}")).into_owned();
    // `access point: my little home net (secured)`: such a name goes on to the next bracket or colon.
    let t = replace_along(&t, NAME, |l, at| {
        let from = p.whole_name.find_at(l, at)?.end();
        let rest = &l[from..];
        let end = rest.find(['(', ':', '\'', '"', '[', ',']).unwrap_or(rest.len());
        let region = rest[..end].trim_end_matches([' ', '.', ';', '-']);
        let raw = word(rest).0;
        if region.is_empty() || address(raw) {
            return Some(Err(from));
        }
        if region.split(' ').all(|w| ordinary(&word(w).1)) {
            return Some(Err(from + region.len()));
        }
        Some(Ok((from, from + region.len())))
    });
    cut_names_after_words(&t)
}

/// `Connected to HoltNet`, `network Holt Family 5G lost`: such a name ends where the sentence goes on.
fn cut_names_after_words(l: &str) -> String {
    names_after(l, &patterns().after_name_word, |_, _| true)
}

/// Takes out the name behind every match of `lead`, if `wanted` says so for that match and the name's first word.
fn names_after(l: &str, lead: &Regex, wanted: impl Fn(&str, &str) -> bool) -> String {
    replace_along(l, NAME, |l, at| {
        let m = lead.find_at(l, at)?;
        let from = m.end();
        if !wanted(m.as_str(), word(&l[from..]).0) {
            return Some(Err(from));
        }
        let (raw, plain) = word(&l[from..]);
        let trimmed = |w: &str| w.trim_end_matches([':', ',', ';', '.', ')', '\'', '"']).len();
        let article = ["the", "a", "my", "our", "your"].contains(&plain.as_str()) && {
            let next = word(l[from + raw.len()..].trim_start());
            !ordinary(&next.1) && !next.0.starts_with(|c: char| "'\"[<(/-".contains(c))
        };
        if (ordinary(&plain) && !article) || address(raw) || raw.starts_with(|c: char| "'\"[<(/-".contains(c)) {
            return Some(Err(from));
        }
        let mut end = from + trimmed(raw);
        while let Some(rest) = l[end..].strip_prefix(' ') {
            let (raw, plain) = word(rest);
            // The kind of network may be part of its name.
            let next = word(rest[raw.len()..].trim_start());
            let small = ["a", "an", "the", "of", "and", "my", "our", "your"].contains(&plain.as_str()) && !ordinary(&next.1) && next.0.starts_with(char::is_alphanumeric);
            let part = raw == "&" || small || ["wifi", "wi-fi", "wireless", "network", "net", "vpn", "new", "old", "one", "two", "first", "last"].contains(&plain.as_str());
            if raw.is_empty() || (ordinary(&plain) && !part) || !raw.starts_with(|c: char| c.is_alphanumeric() || c == '&') {
                break;
            }
            end += 1 + trimmed(raw);
        }
        Some(Ok((from, end)))
    })
}

/// Whether a word on a network line says something of its own and is no name.
pub fn ordinary(w: &str) -> bool {
    const MORE: &[&str] = &[
        "found", "mismatch", "hidden", "broadcast", "length", "invalid", "missing", "required", "requires", "without", "secrets", "secret", "password", "scanning", "scanned", "seen", "selected", "lookup", "disabled", "wifi", "wi-fi", "wireless", "wired", "vpn", "ethernet", "bluetooth", "bridge", "loopback", "new", "old", "same", "other", "another", "all", "first", "last", "next", "too", "many", "only",
        "autoconnect", "auto-activation", "deactivating", "disconnecting", "disconnect", "connect", "connecting", "connected", "reconnect", "reconnecting", "waiting", "trying", "retrying", "starting", "stopping", "removed", "added", "deleted", "modified", "saved", "loaded", "created", "aborted", "cancelled", "canceled", "denied", "rejected", "unknown", "unmanaged", "managed", "assumed",
        "internal", "external", "global", "local", "remote", "peer", "port", "ports", "socket", "gateway", "dns", "dhcp", "ip", "ipv4", "ipv6", "address", "route", "routes", "key", "keys", "security", "signal", "strength", "frequency", "channel", "ap", "station", "supplicant", "wayland", "display", "database", "broker", "bus", "session", "user", "method", "object", "path", "plugin", "applet",
        "done", "resolution", "permanent", "preserve", "unmanage", "restoring", "original", "stable", "random", "restore", "current", "is", "are", "were", "be", "being", "then", "when", "than", "during", "since", "if", "so", "still", "yet", "unreachable", "dropped", "ended", "end", "begin", "between", "through", "over", "out", "per", "its", "their", "there", "these", "those", "every", "each", "both", "one", "two", "may", "must", "should", "would", "never",
    ];
    w.is_empty() || w == "removed" || w == "name" || NOT_NAMES.contains(&w) || MORE.contains(&w)
}

/// An address or a number is not a name (addresses have their own rule), and neither is what the grouping put in.
fn address(raw: &str) -> bool {
    let w = raw.trim_matches(|c: char| !c.is_alphanumeric());
    raw.starts_with("<") || raw.contains("removed]") || (w.bytes().all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.') && w.bytes().any(|b| b.is_ascii_digit() || b == b':'))
}

/// Every quoted text on a line about networks may be a name, but for what the program says itself.
fn cut_quoted_names(t: &str, known: bool) -> String {
    let p = patterns();
    let mut out = String::with_capacity(t.len());
    let mut at = 0;
    while let Some(i) = t[at..].find(['\'', '"']).map(|i| at + i) {
        let q = t[i..].chars().next().unwrap_or('"');
        let from = i + 1;
        let opens = !alnum(t[..i].chars().next_back());
        let end = closing_quote(&t[from..], q).map(|z| from + z);
        // A single quote that never closes is an apostrophe, unless a name was about to start.
        let end = match end {
            Some(z) if opens => z,
            None if opens && t[..i].ends_with(' ') => t.len(),
            _ => {
                out.push_str(&t[at..from]);
                at = from;
                continue;
            }
        };
        let v = &t[from..end];
        // The program's own words (`reason 'none'`, `result 'timeout'`) say what went wrong.
        let own = v.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && ["reason ", "result ", "managed-type: ", "sys-iface-state: ", "op=", "result=", "DHCP client "].iter().any(|w| t[..i].ends_with(w));
        // A folder has its own rule.
        let own = own || (!known && v.starts_with('/') && (t[..i].ends_with(" directory ") || ["/usr/", "/etc/", "/lib", "/bin/", "/sbin/", "/sys/", "/proc/", "/dev/"].iter().any(|r| v.starts_with(r))));
        if v.is_empty() || own || v.trim_start_matches(':').bytes().all(|b| b.is_ascii_digit() || b == b'.') {
            out.push_str(&t[at..end]);
        } else if end < t.len() && says_why(v) && p.reason.is_match(&t[..i]) {
            // `failed to connect modem: 'Serial command timed out'`; a name quoted inside it still goes.
            out.push_str(&t[at..from]);
            out.push_str(&cut_quoted_names(v, known));
        } else {
            out.push_str(&t[at..i]);
            out.push_str(&format!("'{NAME}"));
            if end < t.len() {
                out.push('\'');
            }
            at = (end + 1).min(t.len());
            continue;
        }
        if end < t.len() {
            out.push(q);
        }
        at = (end + 1).min(t.len());
    }
    out.push_str(&t[at..]);
    out
}

/// Whether a quoted text tells what went wrong: it holds a small-letter word that errors are made of.
fn says_why(v: &str) -> bool {
    const WHY: &[&str] = &[
        "timed", "timeout", "required", "not", "no", "unknown", "failed", "failure", "invalid", "unable", "cannot", "can't", "couldn't", "could", "denied", "refused", "rejected", "unavailable", "missing", "unsupported", "expired", "error", "closed", "lost", "unreachable", "wrong", "incorrect", "aborted", "cancelled", "canceled", "disconnected", "disabled", "locked", "busy", "exceeded", "exhausted",
        "terminated", "interrupted", "unexpected", "reset", "too", "already", "without",
    ];
    v.split_whitespace().skip(1).chain(v.split_whitespace().next().filter(|w| w.starts_with(|c: char| c.is_lowercase()) || w.contains("rror"))).any(|w| WHY.contains(&w.trim_matches(|c: char| !c.is_alphanumeric())) || w.contains("rror"))
}

// ---- Bluetooth ----

/// Hardware addresses joined by underscores (`dev_AA_BB_CC_DD_EE_FF`), or by dashes or colons right next to one.
fn cut_bluetooth(l: &str) -> String {
    let re = &patterns().spaced_mac;
    let with = format!("${{1}}{ADDRESS}$2");
    // Twice: two addresses with one character between them share it.
    let once = re.replace_all(l, with.as_str()).into_owned();
    re.replace_all(&once, with.as_str()).into_owned()
}

#[cfg(test)]
#[path = "private_tests.rs"]
mod tests;
