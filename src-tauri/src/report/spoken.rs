//! Secrets a log line tells in other ways than `password=...`: a command written as a list of quoted words, a
//! password told in a sentence (`new password set to ...`), a name and its value side by side, and what somebody
//! typed at the name prompt, which now and then is their password. When it cannot be told whether a word is the secret
//! or only says something about it, a fixed list of such harmless words decides; any other word goes.

use super::names::cut_servers;
use super::private::{cut_network_names, cut_secrets, empty_value, harmless, kind_of, login_pair, more_words, one_value, open_quote, replace_along, secret_span, value_end, word, Kind, NAME, OPENING, OVER, REMOVED, STATUS, WORDS};
use regex::Regex;
use std::sync::OnceLock;

struct Patterns {
    noun: Regex,
    noun_key: Regex,
    is: Regex,
    turned: Regex,
    to: Regex,
    group: Regex,
    whom: Regex,
    colon: Regex,
    directive: Regex,
    identified: Regex,
    call: Regex,
    pair: Regex,
    pair_back: Regex,
    element: Regex,
    piped: Regex,
    login_name: Regex,
    secret_word: Regex,
    typed_name: Regex,
    failed_for: Regex,
    user_is: Regex,
    acct: Regex,
    named_user: [Regex; 6],
    listed: Regex,
    fed: Regex,
    as_password: Regex,
    login_with: Regex,
    protocol: Regex,
    code: Regex,
    set_name: Regex,
    plist: Regex,
    indexed: Regex,
    alone: Regex,
    made: Regex,
    moved: Regex,
    from_to: Regex,
    in_brackets: Regex,
    driver: Regex,
    by_command: Regex,
    later: Regex,
    compared: Regex,
}

fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| {
        let re = |s: &str| Regex::new(s).expect("fixed pattern");
        // The words for a password in the languages this app is likely to meet; `pin`, `token` and the like mean
        // other things too.
        const NOUN: &str = r"password|passwd|passphrase|pass phrase|passcode|passwort|kennwort|passwörter|wachtwoord|wachtwoorden|wachtzin|mot de passe|contrase(?:ñ|n\x{303}?)a|senha|palavra-passe|has(?:ł|l)o|heslo|l(?:ö|o)senord|adgangskode|passord|salasana|jelsz(?:ó|o)|пароль|密码|密碼|パスワード|psk|secret|credentials?|login code|otp|pin|token";
        Patterns {
            noun: re(&format!(r"(?i)({NOUN})")),
            noun_key: re(&format!(r"(?i)^[\w.-]*(?:{WORDS})\d{{0,3}}$")),
            is: re(r"(?i)^[ \t]+(?:(?:is|was|are|ist|war|lautet|es|era|est|était|è|é|jest|är|er|on|equals)(?:[ \t]+(?:now|currently|still|jetzt|nu|ahora|maintenant))?|now[ \t]+is)[ \t]+"),
            turned: re(r"(?i)^(?:[ \t]+(?:has|have|had|is|was|were|been|being|gets|got|successfully|now|ist|wurde|is|werd|werden|ha|sido|a|été|fue|automatically))*[ \t]+(?:re-?)?(?:set|setting|changed|updated|modified|switched|replaced|rotated|converted|overwritten|renamed|gewijzigd|veranderd|ingesteld|aangepast|geändert|gesetzt|cambiad[ao]|changé|modifié)[ \t]+"),
            to: re(r"(?i)^[ \t]*(?:to|from|with|as|into|in|naar|op|van|auf|von|zu|a|en|por|à|de|par|:|=|->|=>)[ \t]+(?:(?:to|be)[ \t]+)?"),
            group: re(r"^[ \t]*(?:\([^()]{0,40}\)|\[[^\[\]]{0,40}\]|#[ \t]?\d+|<n>|\d{1,3}(?:/\d{1,3})?\b)"),
            whom: re(r#"(?i)^[ \t]+(?:for|of|voor|van|für|von|para|de|pour)[ \t]+(?:(?:the|user|username|account|network|host|wifi|gebruiker|benutzer|usuario|utilisateur|login|service|key|file|disk|drive|device|partition|volume|keyring|certificate|repository|repo|database|vault|container|archive|share|server|new|old|root)[ \t]+)*(?:"[^"]*"|'[^']*'|[^\s:='"]+)"#),
            colon: re(r"(?i)^\]?[ \t]*(?:(?:is|was|ist|war|es|est|er)[ \t]*)?(?:(?:…|\.{3})[ \t]*)?(?::=|=>|->|→|[=:：＝]|(?:--?|–|—)[ \t])[ \t]*"),
            directive: re(r"(?i)(?:^|[\s'\x22;])(requirepass|masterauth|rootpw|bindpw|authpass(?:word)?|user_pw|owner_pw|[\w.-]*[_-](?:password|passwd|passphrase|pass|pwd|psk|secret|token|api_?key)|[A-Z][A-Z0-9]*(?:PASSWORD|PASSWD|SECRET|TOKEN))[ \t]+"),
            indexed: re(r#"\[["']([\w.-]+)["']\][ \t]*(?:=>|=|:)[ \t]*"#),
            identified: re(r"(?i)\bidentified(?:[ \t]+(?:with|via)[ \t]+\S+)?[ \t]+(?:by|as|using)[ \t]+(?:password[ \t]+)?"),
            call: re(r#"(?i)(?:password|passwd|passphrase|passwort|wachtwoord|secret|token|api_?key)\([ \t]*(\\*["'])"#),
            // `"name":"password","value":"x"`, `name=password value=x`, `key="db.password" value="x"`
            pair: re(&format!(r#"(?i)\b(?:name|key|id|field|label|param|parameter|variable|var|type|header|option|attribute|k|n)\\*["']?[ \t]*[:=][ \t]*\\*["']?([\w. -]*?(?:{WORDS})\d{{0,3}})\\*["']?(?:[\s,;][^{{}}<>]{{0,200}}?)?[\s,;"']*\b(?:value|val|v|data|content|text|default|contents)\\*["']?[ \t]*[:=][ \t]*"#)),
            pair_back: re(&format!(r#"(?i)\b(?:value|val|v|data|content|text|default|contents)\\*["']?[ \t]*[:=][ \t]*(?:\\*"([^"\\]+)\\*"|\\*'([^'\\]+)\\*'|([^\s,;{{}}"']+))[^{{}}<>]{{0,80}}?\b(?:name|key|id|field|label|param|parameter|variable|var|type|header|option|attribute|k|n)\\*["']?[ \t]*[:=][ \t]*\\*["']?([\w. -]*?(?:{WORDS})\d{{0,3}})(?:\\*["']|[\s,;}}]|$)"#)),
            element: re(&format!(r#"(?i)<\w[^<>]*\b(?:name|key|id|type)=["']([^"'<>]*(?:{WORDS})\d{{0,3}})["'][^<>]*>\s*(?:<\w[^<>]*>\s*)?([^<]+)<"#)),
            piped: re(r"(?i)\b(?:echo|printf)[ \t]+(?:-\w+[ \t]+)*([^|]+?)[ \t]*\|[^|]*?(?:\b(?:ch|smb|k)?passwd\b|\bsudo\b[^|]*-S\b|--password-stdin|--passphrase-fd|--stdin|\bcryptsetup\b|\bkinit\b|\bsshpass\b)"),
            // `docker login -u petra`, `machine example.org login petra password ...`
            login_name: re(r"(?i)(?:\blogin\b(?:[ \t]+[^\s|;-][^\s|;]*)*(?:[ \t]+-{1,2}(?:p|password)[ \t]+\S+)?[ \t]+(?:-u|--user(?:name)?)(?:[ \t]+|=)|\bmachine[ \t]+\S+[ \t]+login[ \t]+)([^\s'\x22]+)"),
            secret_word: re(&format!(r"(?i)^-{{1,2}}[\w.-]*?(?:{WORDS}|passin|passout|pass(?:word|phrase|wd)?[_-]?(?:command|cmd|eval))\d{{0,3}}$")),
            typed_name: re(r"(?i)\b(?:(?:invalid|illegal|unknown|unrecogni[sz]ed|no such|nonexist(?:e|a)nt|non-existent|bad)[ \t]+(?:user(?:[ \t]?name)?|login(?:[ \t]name)?|account)|user(?:name)?[ \t]+(?:unknown|not known|not found))(?:[ \t]*:[ \t]*|[ \t]+)"),
            failed_for: re(r"(?i)(?:\bfailed login\b.*?|\blogin failure\b.*?)[ \t]for[ \t]+"),
            user_is: re(r#"(?i)\b(?:user(?:name)?|account|login)[ \t]+("[^"]*"|'[^']*'|\S+)[ \t]+(?:(?:is|was)[ \t]+)?(?:unknown|not known|not found|does not exist|doesn't exist|not in|unrecogni[sz]ed|from[ \t]+\S+[ \t]+not allowed)"#),
            // Between two words of a list: a comma, spaces, `argv[2]=`, `), Some(`.
            listed: re(r"^(?:[\s,;]+|\s*\)\s*,?\s*\w{1,12}\(\s*|[\s,;]*(?:arg\w*|a|param\w*)?(?:\[(?:\d+|<n>)\]|\d+|<n>)\s*[=:]\s*)$"),
            // What a program was handed: `run(['passwd'], input='x')`
            fed: re(r"(?i)(?:passwd|password|\s-S\b|'-S'|--stdin|cryptsetup|kinit).{0,200}?\b(?:input|stdin)=b?"),
            // `'x' as password`, `x is the password`
            as_password: re(&format!(r#"(?i)("[^"]+"|'[^']+'|\S+)[ \t]+(as|is|was)[ \t]+(?:(?:not|the|a|an|my|your|his|her|their|new|old|current|root|user|admin|wifi|wrong|right|correct|default|actual|real)[ \t]+)*(?:{NOUN})\b"#)),
            // `login petra:x`
            login_with: re(r#"(?i)\b(?:user(?:name)?[:/]pass(?:word)?|logins?|log-?in as|logged in as|sign-?in|credentials?|creds|user(?:name)?|account|combination|combo)[ \t]+([^\s:/'"=<>\[\]()]+)([:/])([^\s'",;]+)"#),
            protocol: re(r"(?:^|^(?:>+|C:|<+)[ \t]*|\bUSER[ \t]+\S+[ \t]+)(?:PASS|AUTH(?:[ \t]+(?:PLAIN|LOGIN|CRAM-MD5|XOAUTH2|EXTERNAL|SCRAM-\S+))?)[ \t]+(\S+)[ \t]*$"),
            code: re(r"(?i)\b(?:(?:unlock|verification|security|pairing|2fa|mfa|two-factor|2-factor|sms|login|access|activation|one-time|confirmation|authentication|backup|recovery|setup|device|safety)[ -]?(?:code|pin|key|number)s?|passkey|puk|pin)(?:[ \t]+(?:is|was|for[ \t]+\S+))?[ \t]*[:=]?[ \t]*(\d[\d -]{2,}\d|[A-Za-z0-9]{3,}(?:-[A-Za-z0-9]{3,})+)"),
            set_name: re(&format!(r"(?i)\b(?:set(?:[ \t]+-\w+)*|setx|setenv)[ \t]+[\w.-]*(?:{WORDS})[ \t]+")),
            plist: re(&format!(r"(?i)<(?:key|name)>[^<]*(?:{WORDS})</(?:key|name)>\s*<\w+>([^<]+)<")),
            // A line that is only the word itself: the next line holds the value.
            alone: re(&format!(r"(?i)^\W*(?:[\w'-]+[ \t]+){{0,3}}(?:{NOUN})\W*$")),
            // `password is generated for root@localhost: x`
            made: re(r"(?i)^(?:[ \t]+(?:is|was|has|been|were|being|randomly|automatically|auto|newly))*[ \t]+(?:re-?)?(?:generated|created|assigned|set|chosen|issued|made)(?:[ \t]+(?:for|to|on|by)[ \t]+\S+?)*[ \t]*:[ \t]+"),
            // `Passwort wurde auf x gesetzt`
            moved: re(r"(?i)^[ \t]+(?:wurde|wird|ist|is|werd|wordt)[ \t]+(?:neu[ \t]+|opnieuw[ \t]+)?(?:auf|zu|op|naar)[ \t]+(\S.*?)[ \t]+(?:gesetzt|zurückgesetzt|geändert|umgestellt|festgelegt|gezet|gewijzigd|veranderd|ingesteld|aangepast)\b"),
            // `Passwort von x auf y geändert`
            from_to: re(r"(?i)^[ \t]+(?:von|van|from|de|du)[ \t]+(\S+)[ \t]+(?:auf|naar|to|à|a|en)[ \t]+(\S+)[ \t]+(?:geändert|umgestellt|gesetzt|gewijzigd|veranderd|aangepast|changed|updated|cambiada|modifié|changé)"),
            // `password (x) is weak`
            in_brackets: re(r#"^[ \t]*[(\[]["'`]?([^()\[\]\s"'`]{4,})["'`]?[)\]]"#),
            // `petra:x@tcp(db:3306)/shop`
            driver: re(r#"([^\s'"=(:]*:[^\s'"]+)@(?:tcp[46]?|udp|unix|cloudsql\w*|pipe|memory|mysql)\("#),
            // `password-command=echo x`, `RESTIC_PASSWORD_COMMAND='...'`
            by_command: re(r"(?i)\b[\w.-]*pass(?:word|phrase|wd)?[_-]?(?:command|cmd|eval)[ \t]*[=:][ \t]*"),
            // `password mismatch: x`
            later: re(r"^((?:[ \t]+[^\s:]+){1,8}?)[ \t]*(?::|=)[ \t]+"),
            compared: re(r"(?i)(?:!=|<>|\bvs\b|\bgot\b|\bexpected\b|\binstead\b)"),
            // The name in other lines about a login: `user "x"`, `bad username [x]`, `user=x` after a failure, `Failed
            // password for x from`, `x is not in the sudoers file`, `FAILED SU (to x) y on`, `new user: name=x`.
            named_user: [
                re(r#"(?i)\b(?:user(?:[ \t]?name)?|role|login(?:[ \t]name)?)(?:[ \t]*[:=][ \t]*|[ \t]+)("[^"]+"|'[^']+'|\[[^\[\]]+\])"#),
                re(r"(?i)(?:authentication (?:failure|failed)|login incorrect|logon failure).*?\b(?:user|username)=([^\s;,\[]+)"),
                re(r"(?i)(?:authentication (?:failure|failed)|login incorrect|logon failure).*?\bruser=([^\s;,\[]+)"),
                re(r"(?i)(?:authentication (?:failure|failed)|login incorrect|logon failure).*?\blogname=([^\s;,\[]+)"),
                re(r#"(?i)(?:\b(?:failed|accepted|postponed) \S+ for (?:invalid user |illegal user )?(\S+) from |\bexceeded for (?:invalid user |illegal user )?(\S+) from |\b(?:authenticating|from) user (\S+) |^(\S+) is not (?:in the sudoers|allowed to run)|\bnew (?:user|group): name=([^\s,]+)|\b(?:passwd|pam|sql|ldap|passwd-file|static|shadow)\(([^,()]+),|\bfailed su (?:\(to|for) ([^)\s]+)|\bfailed su \([^)]*\) (\S+) on |\bqueued on .* by ("[^"]+"))"#),
                re(r#"(?i)(?:-> (\[[^\[\]]+\]) failed|\bpassword for (\[[^\[\]]+\]|"[^"]+"|'[^']+'))"#),
            ],
            acct: re(r#"(\bacct=)("[^"]*"|\S+)"#),
        }
    })
}

/// Words after `the password is`, `password set to` that say something about it.
const ABOUT: &[&str] = &[
    "a", "about", "above", "absent", "accepted", "active", "after", "again", "all", "allowed", "already", "also", "always", "an", "and", "asked", "at", "available", "back", "bad", "based", "be", "because", "been", "before", "being", "below", "between", "blank", "but", "by", "cached", "can", "case", "case-sensitive", "changed", "changing", "checked", "cleared",
    "compromised", "correct", "current", "currently", "default", "different", "disabled", "due", "either", "empty", "enabled", "encrypted", "entered", "exactly", "expire", "expired", "expiring", "fine", "for", "found", "given", "going", "good", "hashed", "hidden", "identical", "if", "in", "incomplete", "insecure", "invalid", "it", "its", "kept", "known",
    "leaked", "less", "likely", "loaded", "locked", "long", "longer", "managed", "mandatory", "masked", "match", "matching", "missing", "more", "needed", "never", "no", "not", "nothing", "now", "null", "of", "off", "ok", "okay", "old", "older", "on", "only", "optional", "or", "out", "part", "passed", "plain", "possibly", "present", "probably", "prompted", "protected",
    "provided", "read", "ready", "received", "redacted", "removed", "requested", "required", "reset", "reused", "right", "safe", "same", "saved", "secure", "sent", "set", "short", "shorter", "shown", "similar", "something", "still", "stored", "strong", "stronger", "supplied", "that", "the", "their", "there", "this", "to", "too", "typed", "unchanged", "unique", "unlocked",
    "unreadable", "unset", "unused", "updated", "used", "using", "valid", "verified", "very", "visible", "weak", "weaker", "what", "when", "where", "which", "will", "within", "without", "wrong", "your", "random", "auto-generated", "generated", "automatically", "never", "high", "low", "busy", "consumed", "revoked", "input", "registered", "invalidated", "regenerated", "renewed", "refreshed", "loading", "pending", "waiting", "skipped", "ignored", "forgotten", "lost", "deleted", "added", "created", "copied", "cancelled", "canceled", "closed", "opened",
    // the same in Dutch, German, French and Spanish
    "onjuist", "ongeldig", "verkeerd", "verlopen", "vereist", "leeg", "niet", "gewijzigd", "te", "falsch", "ungültig", "abgelaufen", "erforderlich", "leer", "nicht", "zu", "incorrecte", "expiré", "requis", "vide", "trop", "incorrecta", "caducada", "vacía", "necesaria", "demasiado", "no",
];

/// Words that follow `password` as part of a name for something else (`password file`, `password check failed`).
pub const THINGS: &[&str] = &[
    "age", "agent", "algorithm", "and", "are", "as", "attempt", "attempts", "auth", "authentication", "authenticator", "backend", "based", "box", "bucket", "cache", "callback", "change", "changes", "characters", "check", "checker", "checking", "checks", "collection", "complexity", "config", "configuration", "conversation", "count", "database", "daemon", "db", "dialog",
    "encryption", "entry", "expiry", "expiration", "exchange", "failure", "field", "file", "files", "flow", "for", "format", "from", "generator", "grant", "handler", "hash", "hashes", "hashing", "helper", "hint", "history", "in", "input", "is", "item", "items", "keeper", "length", "limit", "line", "lifetime", "login", "logins", "lookup", "manager", "method", "mismatch", "mode",
    "module", "name", "of", "on", "only", "option", "or", "page", "parameter", "path", "plugin", "policy", "prompt", "prompts", "protected", "protection", "provider", "quality", "query", "recovery", "refresh", "rejected", "request", "requests", "requirements", "reset", "retry", "retries", "rotation", "rules", "salt", "screen", "script", "server", "service", "services", "session",
    "setting", "settings", "source", "state", "status", "storage", "store", "stores", "strength", "string", "support", "sync", "system", "than", "timeout", "to", "type", "types", "update", "user", "users", "validation", "value", "values", "variable", "verification", "via", "was", "were", "window", "with", "entered", "typed", "again", "twice", "once", "then", "that", "must", "should", "cannot",
    "could", "can", "did", "does", "has", "had", "have", "may", "might", "needs", "will", "would", "stack", "device", "slot", "slots", "size", "ring", "rings", "tokens", "header", "headers", "endpoint", "expires", "per", "number", "numbers", "state", "controller", "group", "groups", "function", "mux", "interrupt",
    "requester", "vault", "wallet", "popup", "caching", "sharing", "saving", "export", "import", "rule", "encoder", "reader", "updater", "feature", "notice", "warning", "reminder", "inputs", "agents", "tool", "utility", "program", "library", "less", "properly", "here", "there", "first", "correctly", "successfully", "incorrectly", "screensaver", "lock", "unlock", "app", "service.",
    // the same in Dutch, German, French and Spanish
    "controle", "wijziging", "wijzigen", "invoer", "bestand", "beheer", "vergeten", "prüfung", "überprüfung", "änderung", "eingabe", "abfrage", "datei", "verwaltung", "vergessen", "vérification", "modification", "saisie", "fichier", "oublié", "verificación", "cambio", "archivo", "olvidada",
];

/// Words that may stand between `password` and its colon and leave it a password (`password attempt 2: x`).
const BETWEEN: &[&str] = &["attempt", "try", "no", "nr", "number", "again", "entered", "typed", "given", "provided", "received", "used", "supplied", "sent", "value", "text", "string", "field", "now", "read", "got", "saved", "here", "below", "confirmation", "confirm", "opnieuw", "nogmaals", "erneut", "wiederholen", "once", "more", "new", "old", "in", "clear", "plain", "cleartext", "plaintext"];

/// Second words of such a description that are not first ones.
const GOES_ON: &[&str] = &["expire", "until", "user", "users", "characters", "tries", "times", "account", "days", "password", "enough", "character", "login", "attempts", "policy", "server", "hours", "minutes", "first", "last", "time", "today", "tomorrow", "every", "each", "one", "another", "root", "system", "database", "config", "memory", "keyring", "file", "authentication"];

fn describes(rest: &str) -> bool {
    let (raw, plain) = word(rest);
    let more = rest[raw.len()..].trim_start();
    let second = word(more).1;
    // `8 characters long`, `90 days old`
    let measure = plain.bytes().all(|b| b.is_ascii_digit()) && ["characters", "character", "chars", "bytes", "digits", "letters", "days", "day", "minutes", "hours", "seconds", "bits", "months", "years"].contains(&second.as_str());
    let known = |w: &str| ABOUT.contains(&w) || STATUS.contains(&w);
    // `correct` says something about it, `correct horse battery staple` is one.
    let ends = second.is_empty() || raw.ends_with([',', '.', ';', ':', ')', '!']) || more.starts_with(['(', '[', '-', '|', '"', '\'']);
    // The two words after it have to be of that kind too.
    let goes_on = || {
        let two: Vec<&str> = more.split_whitespace().take(2).collect();
        let stop = usize::from(two.len() == 2 && !two[0].ends_with([',', '.', ';', ':', ')']));
        two[..=stop].iter().map(|w| word(w).1).all(|w| known(&w) || GOES_ON.contains(&w.as_str()) || THINGS.contains(&w.as_str()) || w.bytes().all(|b| b.is_ascii_digit()))
    };
    plain.is_empty() || measure || (known(&plain) && (ends || goes_on()))
}

fn quoted(rest: &str) -> bool {
    rest.trim_start_matches('\\').starts_with(|c| OPENING.contains(c))
}

/// Where the value behind the next `to` starts, when the line goes on that way after `z` (`from x to y`).
fn after_to(l: &str, z: usize) -> Option<usize> {
    TO.iter().find_map(|w| l[z..].trim_start_matches(|c| OPENING.contains(c)).trim_start().strip_prefix(&format!("{w} "))).map(|r| l.len() - r.len())
}

const TO: &[&str] = &["to", "naar", "zu", "auf", "in", "a", "en", "\u{e0}"];
/// Words in front of the old password.
const OUT_OF: &[&str] = &["from", "van", "von", "de"];
/// Names for an account or a kind of password that may stand in brackets behind the word.
const WHICH: &[&str] = &["root", "admin", "user", "sudo", "luks", "wifi", "ssh", "pam", "sha256", "sha512", "sha1", "md5", "md5crypt", "bcrypt", "scrypt", "argon2", "argon2i", "argon2id", "yescrypt", "pbkdf2", "base64", "utf8", "utf-8", "ascii", "wpa2", "wpa3", "encrypted", "hashed", "optional", "plaintext", "removed"];
/// Words after a value that say what became of it.
const JUDGED: &[&str] = &["is", "was", "did", "does", "not", "ist", "war", "wurde", "wird", "werd", "wordt", "est", "était", "es", "era", "fue", "nicht", "niet", "n'est", "has", "échoué", "échouée", "incorrect", "incorrecte", "refusé", "refusée", "invalide", "erroné", "expiré", "falsch", "abgelehnt", "ungültig", "abgelaufen", "geweigerd", "onjuist", "verlopen", "ongeldig", "verkeerd"];

/// The value at `from`, told in a sentence: a quoted text, or the words up to the end of the sentence or up to one
/// of `stop`. None when the words there describe the password.
fn told(l: &str, from: usize, stop: &[&str]) -> Option<(usize, usize)> {
    if from > l.len() {
        return None;
    }
    let rest = &l[from..];
    if quoted(rest) {
        return one_value(l, from).ok();
    }
    if describes(rest) {
        return None;
    }
    let around = open_quote(&l[..from]);
    let mut end = value_end(rest, around);
    if empty_value(&rest[..end]) || end == 0 {
        return None;
    }
    let more = more_words(&rest[end..], around);
    let tail = &rest[end..end + more];
    // `from x to y`: x ends before the word `to`.
    end += stop.iter().filter_map(|w| tail.find(&format!(" {w} "))).min().unwrap_or(more);
    Some((from, from + end))
}

/// Words before `password` after which the next word is one that somebody used.
const USED: &[&str] = &["using", "with", "tried", "trying", "typed", "typing", "entered", "entering", "supplied", "sent", "sending", "guessed", "got", "accepted", "met", "mit", "con", "avec"];

/// `new password set to x`, `password (attempt 2): x`, `wachtwoord is x`, `password for anna: x`, `tried password x`.
fn cut_told(l: &str) -> String {
    let p = patterns();
    // `changed from x to y`: where y is looked for once x is found.
    let mut second = None;
    replace_along(l, REMOVED, |l, at| {
        if let Some(from) = second.take().filter(|&f| f >= at) {
            if let Some(v) = told(l, from, &[]) {
                return Some(Ok(v));
            }
        }
        let m = p.noun.find_at(l, at)?;
        let noun = m.as_str().to_lowercase();
        // The noun is a word of its own, or ends one (`userPassword`, `db_password`).
        let mut i = m.end();
        if l[i..].starts_with('s') && !l[i + 1..].starts_with(char::is_alphanumeric) {
            i += 1;
        }
        let next = Err(m.end());
        if l[i..].starts_with(|c: char| c.is_alphanumeric() || c == '_' || c == '-') {
            return Some(next);
        }
        let mixed_word = l[..m.start()].chars().next_back().is_some_and(char::is_alphanumeric);
        // `pin`, `token` and `secret` mean other things too: only a value that is clearly one goes.
        let loose = ["pin", "token", "tokens", "secret", "otp"].contains(&noun.as_str());
        if mixed_word && (loose || noun == "psk") {
            return Some(next);
        }
        let l0 = &l[i..];
        let sure = |span: Option<(usize, usize)>| -> Option<(usize, usize)> { span.filter(|&(a, z)| !loose || l[..a].chars().next_back().is_some_and(|c| OPENING.contains(c)) || l[a..z].bytes().any(|b| b.is_ascii_digit()) || (["secret"].contains(&noun.as_str()) && !l[a..z].contains(' '))) };
        if !loose {
            if let Some(v) = p.moved.captures(l0).and_then(|c| c.get(1)) {
                return Some(if describes(v.as_str()) || empty_value(v.as_str()) { next } else { Ok((i + v.start(), i + v.end())) });
            }
            // Both of `from x to y`, the second when the line is read on.
            if let Some((x, y)) = p.from_to.captures(l0).and_then(|c| Some((c.get(1)?, c.get(2)?))) {
                second = Some(i + y.start());
                return Some(one_value(l, i + x.start()));
            }
            if let Some((all, v)) = p.in_brackets.captures(l0).and_then(|c| Some((c.get(0)?.end(), c.get(1)?))) {
                let (after, plain) = (&l0[all..], word(v.as_str()).1);
                let known = plain.is_empty() || [ABOUT, STATUS, THINGS, BETWEEN, OVER, WHICH].iter().any(|list| list.contains(&plain.as_str()));
                // `password (attempt2): x`, `password (new) set to x` tell it later on.
                let later = p.colon.is_match(after) || p.turned.is_match(after);
                let goes_on = word(after.trim_start()).1;
                if !known && !later && (mixed(v.as_str()) || JUDGED.contains(&goes_on.as_str()) || OVER.contains(&goes_on.as_str())) {
                    return Some(Ok((i + v.start(), i + v.end())));
                }
            }
        }
        // What may stand between the word and what follows it.
        let mut j = 0;
        let mut between = false;
        loop {
            let r = &l0[j..];
            if let Some(g) = p.group.find(r).or_else(|| p.whom.find(r)) {
                between = true;
                j += g.end();
                continue;
            }
            let gap = r.len() - r.trim_start_matches([' ', ',']).len();
            let (raw, plain) = word(&r[gap..]);
            let bare = raw.trim_end_matches([':', '=']);
            if gap > 0 && !plain.is_empty() && BETWEEN.contains(&plain.as_str()) && (raw.len() == bare.len() || raw.len() == bare.len() + 1) {
                between = true;
                j += gap + bare.len();
                continue;
            }
            break;
        }
        if let Some(m) = p.made.find(l0).filter(|_| !loose) {
            let from = i + m.end();
            return Some(if harmless(&l[from..], Kind::Password, false) { next } else { one_value(l, from) });
        }
        for start in if j > 0 { vec![j, 0] } else { vec![0] } {
            let r = &l0[start..];
            let head = i + start;
            if let Some(c) = p.colon.find(r).filter(|c| (between && start > 0) || c.as_str().trim_start().starts_with(|c: char| c.is_alphabetic() || "]\u{2026}.\u{2192}-\u{2013}\u{2014}".contains(c))) {
                let from = head + c.end();
                // `wrong password - try again`: after a dash only one word at the end, or one that is hardly a word.
                let dash = c.as_str().trim_start().starts_with(['-', '\u{2013}', '\u{2014}']) && !c.as_str().contains('>');
                if dash && !mixed(word(&l[from..]).0) && (l[from..].trim().contains(' ') || describes(&l[from..])) {
                    return Some(next);
                }
                return Some(secret_span(&l[..m.start()], &l[from..], Kind::Password, false, false).and_then(|(a, z)| sure(Some((from + a, from + z)))).map_or(next, Ok));
            }
            if let Some(t) = p.turned.find(r) {
                // `set to x`, `changed from x to y`; the second value is found when the line is read on.
                let after = &r[t.end()..];
                let Some(to) = p.to.find(&format!(" {after}")).map(|m| m.end() - 1) else { return Some(next) };
                let value = sure(told(l, head + t.end() + to, TO));
                if let Some((_, z)) = value {
                    second = after_to(l, z);
                }
                return Some(value.map_or(next, Ok));
            }
            if let Some(v) = p.is.find(r) {
                return Some(sure(told(l, head + v.end(), &["for", "and is", "but"])).map_or(next, Ok));
            }
        }
        // `password is generated for root@localhost: x`, `password mismatch: x != y`
        if let Some(c) = p.later.captures(l0).filter(|_| !loose) {
            let from = i + c[0].len();
            let rest = &l[from..];
            const NO_THING: &[&str] = &["for", "from", "of", "on", "is", "was", "as", "to", "with", "in", "entered", "typed", "again", "user", "mismatch", "change", "reset", "update"];
            let thing = c[1].split_whitespace().map(|w| word(w).1).any(|w| THINGS.contains(&w.as_str()) && !NO_THING.contains(&w.as_str()));
            let one = value_end(rest, None) == rest.trim_end().len() || !rest.trim().contains(' ');
            if !thing && !harmless(rest, Kind::Password, false) && !describes(rest) && !c[1].contains(['=', '"', '\'', ',']) {
                if p.compared.is_match(rest) {
                    return Some(Ok((from, l.len())));
                }
                if one || quoted(rest) || mixed(word(rest).0) {
                    return Some(one_value(l, from));
                }
            }
        }
        // `changed root password to x`, `reset password for anna to x`
        let before: Vec<String> = l[..m.start()].split_whitespace().rev().take(6).map(|w| word(w).1).collect();
        const CHANGE: &[&str] = &["set", "sets", "setting", "change", "changed", "changing", "changes", "reset", "resetting", "update", "updated", "updating", "modify", "modified", "rotate", "rotated", "replace", "replaced", "replacing", "switch", "switched", "zet", "wijzig", "gewijzigd", "\u{e4}ndere", "setze"];
        if before.iter().any(|w| CHANGE.contains(&w.as_str())) {
            for start in [j, 0] {
                let r = &l0[start..];
                if let Some(t) = p.to.find(r).filter(|t| t.end() > 1 && !t.as_str().trim_start().starts_with([':', '='])) {
                    let w = t.as_str().trim().to_lowercase();
                    if !["in", "de", "a"].contains(&w.as_str()) {
                        let from = i + start + t.end();
                        let value = sure(told(l, from, &["to", "naar", "auf", "zu"]));
                        if OUT_OF.contains(&w.as_str()) {
                            // `changed password from x to y`; `from default to y` has nothing to hide before `to`.
                            second = value.map_or_else(|| l[from..].split_once(' ').and_then(|(_, r)| after_to(l, l.len() - r.len())), |(_, z)| after_to(l, z));
                        }
                        return Some(value.map_or(next, Ok));
                    }
                }
            }
        }
        // `password [attempt 2] x`, `[password] x`
        if (j > 0 || l0.starts_with(']')) && !loose {
            let j = j.max(1);
            let from = i + j + l0[j..].len() - l0[j..].trim_start().len();
            let (raw, plain) = word(&l[from..]);
            if mixed(raw) && !describes(&l[from..]) && !THINGS.contains(&plain.as_str()) {
                return Some(one_value(l, from));
            }
        }
        // The value right after the word: `with password x`, `password x was refused`, `login anna password x`.
        let gap = l0.len() - l0.trim_start().len();
        // `パスワード「x」` has no space.
        let joined = l0.starts_with(['\u{300c}', '\u{300e}', '\u{201c}', '\u{201e}', '\u{ab}']);
        if (gap == 0 && !joined) || loose {
            return Some(next);
        }
        let from = i + gap;
        // `« x »` has a space inside its quotes.
        let rest = l[from..].strip_prefix(['\u{ab}', '\u{bb}', '\u{2039}']).map_or(&l[from..], str::trim_start);
        let in_quotes = quoted(&l[from..]);
        let (raw, plain) = word(rest);
        if raw.is_empty() || describes(rest) || THINGS.contains(&plain.as_str()) || OVER.contains(&plain.as_str()) || JUDGED.contains(&plain.as_str()) || raw.starts_with(['(', '[', '<', '-', '/', '=', ':', '|', '{', '$', '%', ',', ';', '&']) || raw.ends_with("):") {
            return Some(next);
        }
        let tail = word(rest[raw.len()..].trim_start()).1;
        let turns = before.iter().take(3).any(|w| CHANGE.contains(&w.as_str())) && ["to", "with", "by"].contains(&tail.as_str());
        let judged = OVER.contains(&tail.as_str()) || JUDGED.contains(&tail.as_str());
        let used = before.first().is_some_and(|w| USED.contains(&w.as_str())) || before.iter().take(3).any(|w| w == "login" || w == "user" || w == "username");
        // A word that is no known one and ends the sentence, or stands before `for anna`. `Key type psk registered`
        // and `credentials refetched` are no passwords.
        let last = !(ABOUT.contains(&plain.as_str()) || STATUS.contains(&plain.as_str())) && noun != "psk" && !noun.starts_with("credential") && (rest[raw.len()..].trim().is_empty() || raw.ends_with([',', ';', '.']) || ["for", "from", "by"].contains(&tail.as_str()));
        if !(judged || used || in_quotes || turns || last) || (raw.ends_with(':') && !in_quotes) {
            return Some(next);
        }
        let value = one_value(l, from);
        if let Ok((_, z)) = value {
            // `password 'x' changed to 'y'`, `replaced password x with y`
            let r = l[z..].trim_start_matches(|c| "\"'`\u{201d}\u{2019}\u{bb}".contains(c));
            let to = p.turned.find(r).map_or(0, |m| m.end());
            if to > 0 || turns {
                second = p.to.find(&format!(" {}", r[to..].trim_start())).map(|m| l.len() - r[to..].trim_start().len() + m.end() - 1);
            }
        }
        Some(value)
    })
}

/// A quoted word of a list: where its text starts and ends.
struct Item {
    from: usize,
    to: usize,
}

/// The lists in `l` of two or more quoted words with a comma or a space between them (`['a', 'b']`, `"a" "b"`,
/// also with `\"`), each word with its place.
fn lists(l: &str) -> Vec<Vec<Item>> {
    let mut all: Vec<Vec<Item>> = Vec::new();
    let mut run: Vec<Item> = Vec::new();
    let mut end = 0;
    let mut i = 0;
    let b = l.as_bytes();
    while i < b.len() {
        if !matches!(b[i], b'"' | b'\'') {
            i += 1;
            continue;
        }
        let slashes = l[..i].bytes().rev().take_while(|c| *c == b'\\').count();
        let open = i - slashes;
        let head = &l[..open];
        // `b'x'`, `u'x'`: a letter that belongs to the quote. Any other letter makes it an apostrophe.
        let prefix = head.ends_with(['b', 'u', 'r', 'f']) && !head[..head.len() - 1].ends_with(char::is_alphanumeric);
        if head.ends_with(char::is_alphanumeric) && !prefix {
            i += 1;
            continue;
        }
        let q = b[i] as char;
        let from = i + 1;
        let close = if slashes > 0 { l[from..].find(&format!("{}{q}", "\\".repeat(slashes))) } else { next_quote(&l[from..], q) };
        let Some(to) = close.map(|z| from + z) else {
            i += 1;
            continue;
        };
        let between = &l[end.min(open)..open - usize::from(prefix)];
        let joined = !run.is_empty() && patterns().listed.is_match(between);
        if !joined && !run.is_empty() {
            all.push(std::mem::take(&mut run));
        }
        run.push(Item { from, to });
        end = to + slashes + 1;
        i = end;
    }
    all.push(run);
    all.retain(|r| r.len() > 1);
    all
}

/// The next quote `q` that no letter follows (an item of a list ends at the first one).
fn next_quote(rest: &str, q: char) -> Option<usize> {
    rest.match_indices(q).map(|(i, _)| i).find(|&i| !rest[i + 1..].starts_with(char::is_alphanumeric) && !rest[..i].ends_with('\\'))
}

/// Whether `program` takes a password after its short option `opt`, as a word of its own.
fn takes_password(program: &str, words: &[&str], opt: &str) -> bool {
    let name = program.rsplit('/').next().unwrap_or("").to_lowercase();
    let is = |list: &[&str]| list.iter().any(|p| name == *p || (p.ends_with('*') && name.starts_with(p.trim_end_matches('*'))));
    match opt {
        "-p" | "--p" => is(&["sshpass", "mongo*", "cqlsh", "rdesktop", "influx", "cypher-shell", "rabbitmqadmin", "ncftp*", "clickhouse*", "vncdo"]) || (words.contains(&"login") && is(&["docker", "podman", "buildah", "skopeo", "nerdctl", "helm", "oras", "crane", "oc", "az", "cf", "kubectl", "heroku", "npm"])),
        "-P" => is(&["sqlcmd", "isql", "tsql", "bcp", "ipmitool", "mosquitto*", "unzip", "zip", "zipcloak"]),
        "-a" => is(&["redis-cli", "valkey-cli"]),
        "-k" | "-K" => is(&["openssl"]),
        "-A" | "-X" => is(&["snmp*"]),
        "-w" => is(&["ldap*"]),
        _ => false,
    }
}

/// Programs whose option `-p` holds the password without a space.
fn glued_password(program: &str) -> bool {
    let name = program.rsplit('/').next().unwrap_or("").to_lowercase();
    ["mysql", "mariadb", "7z", "7za", "7zz", "7zr", "rar", "unrar", "sshpass"].iter().any(|p| name.starts_with(p))
}

/// Letters and digits or signs together: hardly a word, a number or a port.
fn mixed(v: &str) -> bool {
    v.chars().count() >= 4 && v.starts_with(char::is_alphabetic) && v.bytes().any(|b| b.is_ascii_digit() || b"!@#$%^&*".contains(&b)) && !v.contains(['/', ':', '='])
}

/// Which words of a command given as a list are secrets: the word, and where in it the secret starts.
/// `around`: the words of the whole line, for a program that is named outside the list (`{"args": ["-p", "x"], "cmd":
/// "sshpass"}`).
fn secret_words(words: &[&str], around: &[&str]) -> Vec<(usize, usize, &'static str)> {
    let p = patterns();
    let mut out = Vec::new();
    let place = |words: &[&str]| words.iter().position(|w| ["-p", "-P", "-a", "-w", "-A", "-k"].iter().any(|o| takes_password(w, words, o)) || glued_password(w));
    let inside = place(words);
    let outside = place(around).filter(|_| inside.is_none());
    let program = inside.map(|k| words[k]).or(outside.map(|k| around[k])).unwrap_or("");
    let known = inside.or(outside.map(|_| 0));
    let all = if inside.is_some() { words } else { around };
    const FIELDS: &[&str] = &["user", "username", "name", "email", "e-mail", "mail", "login", "host", "hostname", "port", "address", "url", "id", "type", "key", "value", "database", "db", "server", "domain", "role", "remember", "submit", "phone", "path", "file", "scope", "service", "account"];
    let mut k = 0;
    while k < words.len() {
        let w = words[k];
        let next = words.get(k + 1).copied();
        // An option without a value is followed by the next option.
        let value = next.filter(|n| !empty_value(n) && !n.starts_with("--") && !(n.len() == 2 && n.starts_with('-')));
        let asks = ["--no-", "--ask-", "--prompt"].iter().any(|s| w.starts_with(s)) || w.ends_with("-stdin") || w.ends_with("-file");
        if let Some(v) = value {
            if (p.secret_word.is_match(w) && !asks) || (k > known.unwrap_or(usize::MAX - 1).saturating_sub(1) && takes_password(program, all, w)) || (outside.is_some() && takes_password(program, all, w)) {
                out.push((k + 1, 0, REMOVED));
                k += 2;
                continue;
            }
            if ["-u", "-U", "--user", "--username", "--proxy-user", "--userpwd", "--login", "--creds", "--basic-auth"].contains(&w) {
                if login_pair(v) || v.contains('%') {
                    out.push((k + 1, 0, REMOVED));
                } else if words[..k].contains(&"login") {
                    out.push((k + 1, 0, NAME));
                }
                k += 2;
                continue;
            }
            // `setenv("DB_PASSWORD", "x")`, `("password", "x")`
            let bare = p.noun_key.is_match(w) && matches!(kind_of(w), Some(Kind::Password | Kind::Token | Kind::Header));
            let low = v.to_lowercase();
            if bare && (words.len() - k <= 3 || mixed(v)) && !FIELDS.contains(&low.as_str()) && !p.noun_key.is_match(v) && !STATUS.contains(&low.as_str()) {
                out.push((k + 1, 0, REMOVED));
                k += 2;
                continue;
            }
        }
        if let Some(v) = w.strip_prefix("-hp").or_else(|| w.strip_prefix("-p")).filter(|v| !v.is_empty()) {
            if glued_password(program) || mixed(v) {
                out.push((k, w.len() - v.len(), REMOVED));
            }
        }
        if words[0].ends_with("htpasswd") && k + 1 == words.len() && words.len() >= 4 {
            out.push((k, 0, REMOVED));
        }
        k += 1;
    }
    out
}

fn cut_lists(l: &str) -> String {
    let mut out = String::with_capacity(l.len());
    let mut last = 0;
    let around: Vec<&str> = l.split(|c: char| !(c.is_alphanumeric() || "-_./".contains(c))).filter(|w| !w.is_empty()).collect();
    for run in lists(l) {
        let words: Vec<&str> = run.iter().map(|i| &l[i.from..i.to]).collect();
        for (k, skip, with) in secret_words(&words, &around) {
            out.push_str(&l[last..run[k].from + skip]);
            out.push_str(with);
            last = run[k].to;
        }
    }
    out.push_str(&l[last..]);
    out
}

/// Names and values side by side: `{"name":"password","value":"x"}`, `<entry key="password">x</entry>`,
/// `IDENTIFIED BY 'x'`, `requirepass x`, `echo x | passwd --stdin`.
fn cut_pairs(l: &str) -> String {
    let p = patterns();
    let secret = |key: &str| kind_of(key.trim()).is_some();
    let t = replace_along(l, REMOVED, |l, at| {
        let c = p.pair.captures_at(l, at)?;
        let (all, next) = (c.get(0)?, Err(c.get(1)?.end()));
        Some(if secret(&c[1]) { one_value(l, all.end()).or(next) } else { next })
    });
    let t = replace_along(&t, REMOVED, |l, at| {
        let c = p.pair_back.captures_at(l, at)?;
        let v = c.get(1).or(c.get(2)).or(c.get(3))?;
        Some(if secret(&c[4]) && !empty_value(v.as_str()) { Ok((v.start(), v.end())) } else { Err(v.end()) })
    });
    let t = replace_along(&t, REMOVED, |l, at| {
        let c = p.element.captures_at(l, at)?;
        let v = c.get(2)?;
        Some(if secret(&c[1]) && !empty_value(v.as_str()) { Ok((v.start(), v.end())) } else { Err(v.end()) })
    });
    // `config["password"] = "x"`
    let t = replace_along(&t, REMOVED, |l, at| {
        let c = p.indexed.captures_at(l, at)?;
        let (from, next) = (c.get(0)?.end(), Err(c.get(1)?.end()));
        Some(if secret(&c[1]) { one_value(l, from).or(next) } else { next })
    });
    let t = replace_along(&t, REMOVED, |l, at| {
        let from = p.identified.find_at(l, at)?.end();
        Some(one_value(l, from))
    });
    let t = replace_along(&t, REMOVED, |l, at| {
        let c = p.call.captures_at(l, at)?;
        Some(one_value(l, c.get(1)?.start()))
    });
    let t = replace_along(&t, REMOVED, |l, at| {
        let v = p.piped.captures_at(l, at)?.get(1)?;
        Some(if v.as_str().contains("removed]") { Err(v.end()) } else { Ok((v.start(), v.end())) })
    });
    let t = replace_along(&t, NAME, |l, at| {
        let v = p.login_name.captures_at(l, at)?.get(1)?;
        Some(if v.as_str().contains(':') || v.as_str().contains("removed]") { Err(v.end()) } else { Ok((v.start(), v.end())) })
    });
    let t = replace_along(&t, REMOVED, |l, at| {
        let v = p.plist.captures_at(l, at)?.get(1)?;
        Some(if empty_value(v.as_str()) { Err(v.end()) } else { Ok((v.start(), v.end())) })
    });
    let t = replace_along(&t, REMOVED, |l, at| {
        let m = p.fed.find_at(l, at)?;
        Some(if l[m.end()..].starts_with(['"', '\'']) { one_value(l, m.end()) } else { Err(m.end()) })
    });
    let t = replace_along(&t, REMOVED, |l, at| {
        let v = p.code.captures_at(l, at)?.get(1)?;
        Some(if v.as_str().bytes().any(|b| b.is_ascii_digit()) { Ok((v.start(), v.end())) } else { Err(v.end()) })
    });
    let t = replace_along(&t, REMOVED, |l, at| {
        let v = p.protocol.captures_at(l, at)?.get(1)?;
        Some(if describes(&v.as_str().to_lowercase()) || empty_value(v.as_str()) || v.as_str().contains("removed]") { Err(v.end()) } else { Ok((v.start(), v.end())) })
    });
    let t = replace_along(&t, REMOVED, |l, at| {
        let m = p.driver.captures_at(l, at)?.get(1)?;
        Some(Ok((m.start(), m.end())))
    });
    let t = replace_along(&t, REMOVED, |l, at| {
        let from = p.by_command.find_at(l, at)?.end();
        Some(secret_span(&l[..from], &l[from..], Kind::Password, false, false).map_or(Err(from), |(a, z)| Ok((from + a, from + z))))
    });
    let t = replace_along(&t, REMOVED, |l, at| {
        let c = p.login_with.captures_at(l, at)?;
        let (a, slash, b) = (c.get(1)?, &c[2] == "/", c.get(3)?);
        let digits = b.as_str().bytes().all(|b| b.is_ascii_digit());
        let pair = if slash { mixed(b.as_str()) } else { !digits && login_pair(&l[a.start()..b.end()]) };
        Some(if pair && !l[a.start()..b.end()].contains("removed]") { Ok((a.start(), b.end())) } else { Err(a.end()) })
    });
    let t = replace_along(&t, REMOVED, |l, at| {
        let c = p.as_password.captures_at(l, at)?;
        let v = c.get(1)?;
        let (text, plain) = (v.as_str(), word(v.as_str()).1);
        let quote = usize::from(text.starts_with(['"', '\'']) && text.len() > 1 && text.ends_with(['"', '\'']));
        const NOT: &[&str] = &["what", "this", "that", "it", "which", "here", "where", "how", "there", "who", "and", "or", "password", "string", "value", "input", "word", "text", "token", "removed", "same"];
        let own = quote > 0 || mixed(text) || (!c[2].eq_ignore_ascii_case("as") && !NOT.contains(&plain.as_str()) && !ABOUT.contains(&plain.as_str()));
        Some(if own && !empty_value(text) && !text.contains("removed]") && !text.ends_with([':', '=']) { Ok((v.start() + quote, v.end() - quote)) } else { Err(v.end()) })
    });
    [&p.directive, &p.set_name].iter().fold(t, |t, re| replace_along(&t, REMOVED, |l, at| {
        let from = re.find_at(l, at)?.end();
        let rest = &l[from..];
        let plain = word(rest).1;
        if describes(rest) || THINGS.contains(&plain.as_str()) || OVER.contains(&plain.as_str()) || rest.starts_with(['=', ':', '-', '|', '(', '[', '<']) {
            return Some(Err(from));
        }
        Some(one_value(l, from))
    }))
}

/// What was typed as a name at a login that failed: people type their password there, and any other name is
/// somebody's too.
pub fn cut_typed_names(l: &str) -> String {
    let p = patterns();
    const NO_NAME: &[&str] = &["or", "and", "name", "names", "id", "ids", "in", "on", "for", "from", "is", "was", "error", "agent", "session", "service", "unit", "manager", "data", "input", "type", "group", "to", "not", "with", "at", "by", "config", "configuration", "file", "directory", "bus", "profile", "account", "accounts", "namespace", "namespaces", "does", "login", "password", "of", "when", "while", "root", "nobody", "the", "a", "attempt", "slice", "timer", "target", "socket"];
    // The name ends before ` from 1.2.3.4`, ` port`, a bracket, a comma or the line's end; it may hold spaces.
    let ends = |rest: &str| -> usize {
        // `rosebud 192.0.2.7 port 4`: the address ends it as well.
        let address = |w: &str| w.len() > 6 && w.bytes().all(|b| b.is_ascii_hexdigit() || b".:".contains(&b)) && w.bytes().filter(|b| b".:".contains(b)).count() >= 3;
        let rest = &rest[..rest.match_indices(' ').map(|(i, _)| i).find(|&i| address(word(&rest[i + 1..]).0)).unwrap_or(rest.len())];
        let low = rest.to_ascii_lowercase() + " ";
        let z = [" from ", " port ", " on ", " [", ", ", "; ", " (", " by ", " in ", " - "].iter().filter_map(|s| low.find(s)).min().unwrap_or(rest.len());
        rest[..z].trim_end_matches(['.', ':', ' ']).len()
    };
    let find = |l: &str, from: usize| -> Result<(usize, usize), usize> {
        let rest = &l[from..];
        let plain = word(rest).1;
        // ` from 192.0.2.7` behind it: then it is a name, whatever it is.
        let typed = rest.split(" from ").nth(1).is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit())) && !rest.starts_with(['[', '(', ' ']);
        if (!typed && (plain.is_empty() || NO_NAME.contains(&plain.as_str()) || rest.starts_with(['[', '(', '<']))) || plain == "root" || rest.starts_with("from ") || rest.starts_with("to the underlying") {
            return Err(from);
        }
        if quoted(rest) { one_value(l, from) } else { Ok((from, from + ends(rest))) }
    };
    let t = replace_along(l, NAME, |l, at| Some(find(l, p.typed_name.find_at(l, at)?.end())));
    let t = replace_along(&t, NAME, |l, at| Some(find(l, p.failed_for.find_at(l, at)?.end())));
    let t = replace_along(&t, NAME, |l, at| {
        let m = p.user_is.captures_at(l, at)?.get(1)?;
        Some(find(&l[..m.end()], m.start()).or(Err(m.end())))
    });
    // Accounts of the system say nothing about a person.
    const SYSTEM: &[&str] = &["root", "nobody", "gdm", "sddm", "lightdm", "greeter", "polkitd", "dbus", "messagebus", "avahi", "rtkit", "colord", "cups", "geoclue", "plasmalogin", "flatpak", "tss", "uuidd", "pcscd", "sshd", "mail", "ftp", "git", "http", "www-data", "postgres", "mysql", "daemon", "bin", "user", "none", "unknown", "(unknown)", "<n>", "null", "?", ""];
    let t = p.named_user.iter().fold(t, |t, re| replace_along(&t, NAME, |l, at| {
        let m = re.captures_at(l, at)?.iter().skip(1).flatten().next()?;
        let v = m.as_str();
        // A quote or bracket that opens the name; it need not close in what the pattern found.
        let quote = usize::from(v.starts_with(['"', '\'', '[']) && v.len() > 1);
        let close = usize::from(quote > 0 && v.len() > 2 && v.ends_with(['"', '\'', ']']));
        let name = v[quote..v.len() - close].to_lowercase();
        Some(if SYSTEM.contains(&name.as_str()) || name.starts_with("systemd-") || v.contains("removed]") || v.contains("[name") || name.contains(':') { Err(m.end()) } else { Ok((m.start() + quote, m.end() - close)) })
    }));
    replace_along(&t, NAME, |l, at| {
        let m = p.acct.captures_at(l, at)?.get(2)?;
        let (open, close) = (usize::from(m.as_str().starts_with('"')), usize::from(m.as_str().len() > 1 && m.as_str().ends_with('"')));
        let v = m.as_str().trim_matches('"');
        Some(if ["root", "", "(unknown)", "?"].contains(&v) || v.contains("removed]") { Err(m.end()) } else { Ok((m.start() + open, m.end() - close)) })
    })
}

/// `l` without the secrets told in one of the ways above.
pub fn cut_spoken(l: &str) -> String {
    cut_told(&cut_pairs(&cut_lists(l)))
}

/// `line` (already scrubbed on its own) follows `prev` in one message, whose last words so far are `tail`: what they
/// announce at their end (`password:`, `--password`, `SSID`, an open quote) is taken out of `line`'s start.
pub fn carried(tail: &str, prev: &str, line: &str, source: &str) -> String {
    if prev.trim().is_empty() || line.trim().is_empty() {
        return line.to_string();
    }
    let cut = |s: &str| cut_servers(&cut_network_names(&cut_typed_names(&cut_secrets(&cut_spoken(s))), source), source);
    // `- --password` and `- x` are two entries of one list.
    let body = line.trim_start();
    let body = body.strip_prefix("- ").unwrap_or(body);
    let lead = &line[..line.len() - body.len()];
    // `Password` on a line of its own, and one word on the next.
    if patterns().alone.is_match(prev) && !body.trim().contains(' ') && !describes(body.trim()) && !empty_value(body) && !THINGS.contains(&word(body).1.as_str()) && body.contains(char::is_alphanumeric) {
        return format!("{lead}{REMOVED}");
    }
    // `Authorization: Bearer` at the end: the next word is the token.
    let last = word(tail.rsplit(' ').next().unwrap_or("")).1;
    if last == "bearer" || (["basic", "digest", "negotiate", "ntlm", "token"].contains(&last.as_str()) && prev.to_lowercase().contains("auth")) {
        return one_value(body, 0).map_or(line.to_string(), |(a, z)| format!("{lead}{}{REMOVED}{}", &body[..a], &body[z..]));
    }
    let (alone, both) = (cut(tail), cut(&format!("{tail} {body}")));
    match both.strip_prefix(alone.as_str()) {
        Some(r) if r.starts_with(' ') => format!("{lead}{}", &r[1..]),
        // A value in quotes that goes on over the line's end.
        Some(r) if r.len() < body.len() && open_quote(tail).is_some() => format!("{lead}{r}"),
        _ => line.to_string(),
    }
}
