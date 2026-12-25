use super::feed::{decode_entities, parse_date, parse_feed, plain_text, limit_chars, EXCERPT_CHARS, MAX_DOC};
use super::fetch::redirect_target;
use super::*;
use crate::runner::FakeRunner;
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/news").join(name)).unwrap()
}

fn utc(s: &str) -> i64 {
    parse_date(s).unwrap_or_else(|| panic!("date {s}"))
}

/// The pretend "now" of these tests: 10 December 2026, noon.
fn now() -> i64 {
    utc("2026-12-10T12:00:00Z")
}

const ARCH_URL: &str = "https://archlinux.org/feeds/news/";
const CACHY_URL: &str = "https://cachyos.org/rss.xml";

// ---- the parser ----

#[test]
fn an_rss_feed_is_read_into_plain_items() {
    let items = parse_feed("Arch Linux news", "archlinux.org", &fixture("arch-rss.xml"));
    assert_eq!(items.len(), 6);
    let m = &items[0];
    assert_eq!(m.title, "Example package needs manual intervention");
    assert_eq!(m.source, "Arch Linux news");
    assert_eq!(m.date_s, Some(utc("2026-12-08T10:30:00Z")));
    assert!(m.needs_action);
    assert_eq!(m.link.as_deref(), Some("https://archlinux.org/news/example-package-manual-intervention/"));
    assert_eq!(m.excerpt, "The example-pkg package & its helpers changed. Before upgrading, stop the example service and remove the old config.");
    for bad in ["<", ">", "alert", "color", "script"] {
        assert!(!m.excerpt.contains(bad), "{bad} left in {:?}", m.excerpt);
    }
    // Escaped markup in a description is also plain text afterwards; the word list says nothing is needed here.
    assert_eq!(items[1].excerpt, "A new mirror joined. Nothing to do.");
    assert!(!items[1].needs_action);
    assert_eq!(items[1].date_s, Some(utc("2026-11-28T08:00:00Z")));
    assert_eq!(items[2].date_s, Some(utc("2026-06-01T06:00:00Z")), "the +0200 offset is applied");
}

#[test]
fn a_link_is_kept_only_when_it_is_https_on_the_feeds_own_host() {
    let items = parse_feed("Arch Linux news", "archlinux.org", &fixture("arch-rss.xml"));
    assert_eq!(items[3].title, "Link elsewhere");
    assert_eq!(items[3].link, None);
    assert_eq!(items[4].link, None, "plain http is dropped");
    assert!(items[5].link.is_some());
    // The same document read as another feed's keeps none of the links.
    assert!(parse_feed("X", "cachyos.org", &fixture("arch-rss.xml")).iter().all(|i| i.link.is_none()));
}

#[test]
fn an_item_without_a_date_is_kept_with_no_date() {
    let items = parse_feed("Arch Linux news", "archlinux.org", &fixture("arch-rss.xml"));
    assert_eq!(items[5].title, "No date at all");
    assert_eq!(items[5].date_s, None);
}

#[test]
fn an_atom_feed_is_read_the_same_way() {
    let items = parse_feed("CachyOS news", "cachyos.org", &fixture("cachy-atom.xml"));
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].title, "Kernel & driver update, action required");
    assert!(items[0].needs_action, "from the title alone");
    assert_eq!(items[0].link.as_deref(), Some("https://cachyos.org/blog/kernel-driver/"), "the page, not the enclosure");
    assert_eq!(items[0].date_s, Some(utc("2026-12-09T08:00:00Z")), "the published time with its offset");
    assert_eq!(items[0].excerpt, "New kernel & drivers.");
    assert_eq!(items[1].excerpt, "Release Many changes.");
    assert_eq!(items[1].date_s, Some(utc("2026-11-20T12:00:00Z")), "updated stands in when there is no published");
    assert_eq!(items[1].link.as_deref(), Some("https://cachyos.org/blog/release/"));
}

#[test]
fn an_entity_bomb_and_an_external_entity_are_never_expanded() {
    let items = parse_feed("Arch Linux news", "archlinux.org", &fixture("hostile-bomb.xml"));
    assert_eq!(items.len(), 1);
    let it = &items[0];
    assert_eq!(it.title, "&lol4; and &xxe; and", "custom entities stay as written; the numeric ones became a tag that was then removed");
    assert!(it.excerpt.len() < 100, "{:?}", it.excerpt);
    assert!(!it.excerpt.contains("root:"), "no file was read");
}

#[test]
fn entities_decode_once_and_only_the_plain_ones() {
    assert_eq!(decode_entities("a &lt;b&gt; &amp;amp; &quot;q&quot; &apos;s&apos; &#65;&#x42;"), "a <b> &amp; \"q\" 's' AB");
    assert_eq!(decode_entities("&unknown; & alone &#; &#xZZ; &#1114112; &#0;"), "&unknown; & alone &#; &#xZZ; &#1114112; &#0;");
    assert_eq!(plain_text("<p>One&nbsp;two</p><br/>three &hellip;"), "One two three …");
    assert_eq!(plain_text("1 < 2 and <b>bold</b> <img src=x onerror=alert(1)> end"), "1 < 2 and bold end");
    assert_eq!(plain_text("before<script type=x>if (a<b) {}</SCRIPT>after<style>x{}</style>!"), "before after !");
    assert_eq!(plain_text("unterminated <a href=\"x"), "unterminated");
    assert_eq!(plain_text("  tabs\t\nand\u{0}control\u{7} chars  "), "tabs and control chars");
}

#[test]
fn texts_are_cut_to_their_limits() {
    assert_eq!(limit_chars("short", 10), "short");
    let cut = limit_chars(&"word ".repeat(400), EXCERPT_CHARS);
    assert!(cut.chars().count() <= EXCERPT_CHARS && cut.ends_with('…'));
    assert!(limit_chars(&"é".repeat(1000), 600).chars().count() <= 600);
}

fn one_item(inner: &str) -> Vec<u8> {
    format!("<rss><channel><item>{inner}</item></channel></rss>").into_bytes()
}

#[test]
fn huge_fields_deep_nesting_and_broken_documents_are_safe() {
    // A description of a megabyte: read only up to the document limit, excerpt at most 600 characters.
    let big = format!("<title>t</title><description>{}</description>", "x".repeat(400_000));
    let items = parse_feed("S", "archlinux.org", &one_item(&big));
    assert_eq!(items.len(), 1);
    assert!(items[0].excerpt.chars().count() <= EXCERPT_CHARS);
    // Past the document limit the rest is simply not read (the fetcher never delivers that much anyway).
    let past = format!("<title>t</title><description>{}</description>", "x".repeat(1_000_000));
    assert!(parse_feed("S", "archlinux.org", &one_item(&past)).len() <= 1);
    let long_title = format!("<title>{}</title>", "T".repeat(10_000));
    assert!(parse_feed("S", "archlinux.org", &one_item(&long_title))[0].title.chars().count() <= 200);
    // Thousands of nested and of unclosed tags.
    for doc in [
        format!("<rss><channel><item><title>x</title>{}</item></channel></rss>", "<a>".repeat(50_000)),
        format!("<rss><channel>{}", "<item><title>x</title>".repeat(5_000)),
        "<<<<<<>>>>><<!<![CDATA[<?<!--".to_string(),
        "<item><title>no root</title></item>".to_string(),
        "<rss><item><title>x</title><pubDate>".to_string() + &"9".repeat(100_000),
        "<rss><item><title attr='unclosed>x</title></item></rss>".to_string(),
        "\u{0}\u{1}\u{2}<item>\u{ffff}</item>".to_string(),
        String::new(),
    ] {
        let items = parse_feed("S", "archlinux.org", doc.as_bytes());
        assert!(items.len() <= 50);
    }
    // Bytes that are not text at all.
    let junk: Vec<u8> = (0..5000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    assert!(parse_feed("S", "archlinux.org", &junk).len() <= 50);
    // An enormous document is cut at the limit.
    let mut doc = String::from("<rss><channel>");
    while doc.len() < MAX_DOC * 3 {
        doc.push_str("<item><title>t</title></item>");
    }
    assert_eq!(parse_feed("S", "archlinux.org", doc.as_bytes()).len(), 50);
}

#[test]
fn items_without_a_title_are_left_out_and_a_missing_date_is_fine() {
    let doc = b"<rss><channel><item><description>no title</description></item><item><title>  </title></item><item><title>ok</title></item></channel></rss>";
    let items = parse_feed("S", "archlinux.org", doc);
    assert_eq!(items.len(), 1);
    assert_eq!((items[0].title.as_str(), items[0].date_s, items[0].link.clone()), ("ok", None, None));
}

#[test]
fn unescaped_markup_inside_a_description_is_still_plain_text() {
    let items = parse_feed("S", "archlinux.org", &one_item("<title>t</title><description>Hello <b>there</b> <a href='x'>link</a></description>"));
    assert_eq!(items[0].excerpt, "Hello there link");
}

#[test]
fn dates_in_both_formats_and_nothing_else() {
    assert_eq!(parse_date("Tue, 08 Dec 2026 10:30:00 +0000"), Some(utc("2026-12-08T10:30:00Z")));
    assert_eq!(parse_date("08 Dec 2026 10:30 GMT"), Some(1_796_725_800));
    assert_eq!(parse_date("Tue, 08 Dec 2026 10:30:00 -0500"), parse_date("2026-12-08T15:30:00Z"));
    assert_eq!(parse_date("2026-12-08T10:30:00.123+01:00"), parse_date("2026-12-08T09:30:00Z"));
    assert_eq!(parse_date("2026-12-08"), parse_date("2026-12-08T00:00:00Z"));
    for bad in ["", "yesterday", "2026-13-40T00:00:00Z", "Tue, 32 Dec 2026 10:30:00 +0000", "1969-01-01", "9999-01-01", "2026-12-08T25:00:00Z", "Tue, 08 Dec 2026 10:30:00 +9999", &"1".repeat(500)] {
        assert_eq!(parse_date(bad), None, "{bad:?}");
    }
}

// ---- the word list ----

#[test]
fn the_word_list_marks_news_that_needs_something_done() {
    for t in [
        "Manual intervention required for foo",
        "Package bar REQUIRES MANUAL steps",
        "Action required before the next release",
        "Please act before upgrading the kernel",
        "Before updating, remove the old file",
        "Before you upgrade: read this",
        "before you update make a backup",
        "Manual action is needed",
        "Intervention needed",
    ] {
        assert!(needs_action(t, ""), "{t}");
        assert!(needs_action("Plain title", t), "{t}");
    }
    for t in ["A new mirror joined", "Release notes for 6.12", "We updated the website before lunch", "Manual pages were refreshed", ""] {
        assert!(!needs_action(t, ""), "{t}");
    }
}

// ---- addresses ----

#[test]
fn only_plain_https_addresses_have_a_host() {
    assert_eq!(https_host("https://archlinux.org/news/x/").as_deref(), Some("archlinux.org"));
    assert_eq!(https_host("HTTPS://ArchLinux.org").as_deref(), Some("archlinux.org"));
    assert_eq!(https_host("https://archlinux.org:443/x").as_deref(), Some("archlinux.org"));
    for bad in [
        "http://archlinux.org/",
        "ftp://archlinux.org/",
        "//archlinux.org/",
        "https://archlinux.org@evil.example/",
        "https://evil.example\\@archlinux.org/",
        "https://archlinux.org:8443/",
        "https://arch linux.org/",
        "https://archlinux.org/a b",
        "https://[::1]/",
        "https://exämple.org/",
        "https:///path",
        "https://.archlinux.org/",
        "https://archlinux..org/",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "",
    ] {
        assert_eq!(https_host(bad), None, "{bad:?}");
    }
    assert_ne!(https_host("https://archlinux.org.evil.example/").as_deref(), Some("archlinux.org"));
    assert_ne!(https_host("https://evilarchlinux.org/").as_deref(), Some("archlinux.org"));
}

#[test]
fn redirects_stay_on_the_same_host_over_https() {
    assert_eq!(redirect_target("archlinux.org", "/feeds/news.xml").unwrap(), "https://archlinux.org/feeds/news.xml");
    assert_eq!(redirect_target("archlinux.org", "https://archlinux.org/new/").unwrap(), "https://archlinux.org/new/");
    for bad in ["http://archlinux.org/x", "https://evil.example/x", "//evil.example/x", "https://archlinux.org.evil.example/", "ftp://archlinux.org/", "relative/path", ""] {
        assert!(redirect_target("archlinux.org", bad).is_err(), "{bad:?}");
    }
}

#[test]
fn the_real_fetcher_refuses_every_address_but_the_two_constants_before_any_request() {
    let f = UreqFetcher::new();
    for url in ["http://archlinux.org/feeds/news/", "https://example.com/", "https://archlinux.org.evil.example/", "file:///etc/hostname", "https://127.0.0.1/"] {
        assert!(f.get(url, Duration::from_secs(5)).is_err(), "{url}");
    }
    assert_eq!(FEEDS.map(|f| f.url), [ARCH_URL, CACHY_URL]);
    for f in &FEEDS {
        assert!(https_host(f.url).is_some_and(|h| ALLOWED_HOSTS.contains(&h.as_str())));
    }
}

// ---- selection ----

fn item(title: &str, date: Option<i64>) -> Item {
    Item { source: "S".into(), title: title.into(), date_s: date, excerpt: String::new(), link: None, needs_action: false }
}

#[test]
fn only_news_after_the_cutoff_is_selected_newest_first_undated_last() {
    let cutoff = utc("2026-12-05T10:00:00Z");
    let day = 86_400;
    let all = vec![
        item("old", Some(cutoff - day)),
        item("exactly at the cutoff", Some(cutoff)),
        item("no date", None),
        item("newer", Some(cutoff + 2 * day)),
        item("newest", Some(cutoff + 4 * day)),
        item("far future", Some(now() + 10 * day)),
    ];
    let titles: Vec<String> = select(all, cutoff, now()).into_iter().map(|i| i.title).collect();
    assert_eq!(titles, ["newest", "newer", "no date", "far future"], "a date far ahead of the clock is not believed");
}

#[test]
fn at_most_twelve_items_are_shown() {
    let all: Vec<Item> = (0..40).map(|i| item(&format!("n{i}"), Some(now() - i * 60))).collect();
    let v = select(all, now() - 86_400, now());
    assert_eq!(v.len(), MAX_SHOWN);
    assert_eq!(v[0].title, "n0");
}

// ---- the service, with a fake fetcher ----

#[derive(Default)]
struct FakeFetcher {
    calls: Mutex<Vec<String>>,
    replies: Mutex<HashMap<String, Result<Vec<u8>, String>>>,
    budgets: Mutex<Vec<Duration>>,
    delay: Mutex<Duration>,
}

impl FakeFetcher {
    fn answer(&self, url: &str, r: Result<Vec<u8>, String>) {
        self.replies.lock().unwrap().insert(url.into(), r);
    }
    fn calls(&self) -> Vec<String> {
        // Both feeds are asked at the same time, so the order is not fixed.
        let mut c = self.calls.lock().unwrap().clone();
        c.sort_by_key(|u| u != ARCH_URL);
        c
    }
}

impl Fetcher for FakeFetcher {
    fn get(&self, url: &str, budget: Duration) -> Result<Vec<u8>, String> {
        self.budgets.lock().unwrap().push(budget);
        let wait = *self.delay.lock().unwrap();
        std::thread::sleep(wait);
        self.calls.lock().unwrap().push(url.into());
        self.replies.lock().unwrap().get(url).cloned().unwrap_or_else(|| Err("no such address in the test".into()))
    }
}

struct Rig {
    dir: tempfile::TempDir,
    fetcher: Arc<FakeFetcher>,
}

impl Rig {
    fn new() -> Rig {
        let fetcher = Arc::new(FakeFetcher::default());
        fetcher.answer(ARCH_URL, Ok(fixture("arch-rss.xml")));
        fetcher.answer(CACHY_URL, Ok(fixture("cachy-rss.xml")));
        Rig { dir: tempfile::tempdir().unwrap(), fetcher }
    }
    fn log_path(&self) -> PathBuf {
        self.dir.path().join("pacman.log")
    }
    fn news(&self) -> News {
        News::new(self.fetcher.clone(), self.dir.path().join("state").join(CACHE_FILE), self.log_path())
    }
    /// A package log whose last full system update finished at `when`.
    fn update_at(&self, when: &str) {
        let log = format!(
            "[{when}] [PACMAN] Running 'pacman -Syu'\n[{when}] [PACMAN] starting full system upgrade\n[{when}] [ALPM] transaction started\n[{when}] [ALPM] upgraded foo (1 -> 2)\n[{when}] [ALPM] transaction completed\n"
        );
        std::fs::write(self.log_path(), log).unwrap();
    }
}

#[test]
fn the_view_selects_news_published_after_the_last_full_update() {
    let rig = Rig::new();
    rig.update_at("2026-12-05T10:00:00+0000");
    let v = rig.news().view(now(), false).unwrap();
    let titles: Vec<&str> = v.items.iter().map(|i| i.title.as_str()).collect();
    // Dec 9 CachyOS, Dec 8 Arch, then the two other Dec 8 items; the Nov 28 and Nov 20 and June ones are older than the update.
    assert!(titles.contains(&"Example package needs manual intervention"));
    assert!(titles.contains(&"Example release with a step to do first"));
    assert!(!titles.contains(&"Plain announcement about a mirror"));
    assert!(!titles.contains(&"Another note"));
    assert!(!titles.contains(&"An old note"));
    assert_eq!(titles[0], "Example release with a step to do first", "newest first");
    assert!(v.scope.starts_with("News since your last full system update, 5 days ago"), "{}", v.scope);
    assert_eq!(v.failure, None);
    assert_eq!(v.fetched_at, Some(now()));
}

#[test]
fn the_news_line_and_the_updates_box_give_the_same_age() {
    // Two days and an hour ago said "49 hours"-style ages in one place and whole days of 24 hours in the other.
    for (ago, rig) in [(2 * 3600, Rig::new()), (30 * 3600, Rig::new()), (4 * 86_400 + 13 * 3600, Rig::new())] {
        let last = now() - ago;
        let (y, mo, d) = crate::letter::months::civil_from_days(last.div_euclid(86_400));
        let s = last.rem_euclid(86_400);
        rig.update_at(&format!("{y}-{mo:02}-{d:02}T{:02}:{:02}:{:02}+0000", s / 3600, s / 60 % 60, s % 60));
        let said = match crate::timeutil::days_ago(last, now(), &crate::timeutil::local_offset_s) {
            0 => "today".to_string(),
            1 => "1 day ago".to_string(),
            n => format!("{n} days ago"),
        };
        let v = rig.news().view(now(), false).unwrap();
        assert!(v.scope.starts_with(&format!("News since your last full system update, {said}.")), "{said}: {}", v.scope);
    }
}

#[test]
fn with_no_known_update_the_last_thirty_days_are_shown() {
    let rig = Rig::new(); // no package log at all
    let v = rig.news().view(now(), false).unwrap();
    let titles: Vec<&str> = v.items.iter().map(|i| i.title.as_str()).collect();
    assert!(titles.contains(&"Another note"), "Nov 30 is within 30 days of Dec 10");
    assert!(titles.contains(&"Plain announcement about a mirror"));
    assert!(!titles.contains(&"An old note"), "June is not");
    assert!(v.scope.contains("last 30 days") && v.scope.contains("could not tell"), "{}", v.scope);
}

#[test]
fn a_feed_is_asked_for_at_most_every_thirty_minutes_unless_checked_again() {
    let rig = Rig::new();
    let news = rig.news();
    news.view(now(), false).unwrap();
    assert_eq!(rig.fetcher.calls(), [ARCH_URL, CACHY_URL]);
    news.view(now() + 60, false).unwrap();
    news.view(now() + REFETCH_S - 1, false).unwrap();
    assert_eq!(rig.fetcher.calls().len(), 2, "still cached");
    news.view(now() + REFETCH_S, false).unwrap();
    assert_eq!(rig.fetcher.calls().len(), 4, "thirty minutes later");
    news.view(now() + REFETCH_S + 5, true).unwrap();
    assert_eq!(rig.fetcher.calls().len(), 6, "Check again does not wait");
}

#[test]
fn the_cache_on_disk_serves_a_new_start_without_asking_again() {
    let rig = Rig::new();
    rig.news().view(now(), false).unwrap();
    assert!(rig.dir.path().join("state").join(CACHE_FILE).exists());
    let again = rig.news(); // a new start of the app
    let v = again.view(now() + 600, false).unwrap();
    assert_eq!(rig.fetcher.calls().len(), 2, "nothing fetched: the file was still fresh");
    assert!(!v.items.is_empty());
}

#[test]
fn a_failed_fetch_keeps_the_cache_and_says_how_old_it_is() {
    let rig = Rig::new();
    rig.news().view(now(), false).unwrap();
    rig.fetcher.answer(ARCH_URL, Err("offline".into()));
    rig.fetcher.answer(CACHY_URL, Err("offline".into()));
    let later = rig.news(); // reads the file again
    let v = later.view(now() + 3 * 3600, false).unwrap();
    assert!(!v.items.is_empty(), "the older news is still shown");
    let f = v.failure.unwrap();
    assert!(f.starts_with("Could not reach the news just now."), "{f}");
    assert!(f.contains("hat is shown from Arch Linux news was fetched 3 hours ago"), "{f}");
    assert!(f.contains("from CachyOS news was fetched 3 hours ago"), "{f}");
    assert!(!f.to_lowercase().contains("offline"), "the reason is not shown");
    assert_eq!(v.fetched_at, Some(now()));
}

#[test]
fn a_failure_with_nothing_cached_says_nothing_was_fetched_and_one_failing_feed_is_named() {
    let rig = Rig::new();
    rig.fetcher.answer(ARCH_URL, Err("offline".into()));
    let v = rig.news().view(now(), false).unwrap();
    let f = v.failure.unwrap();
    assert_eq!(f, "Could not read all the news just now. Arch Linux news could not be reached, and nothing has been fetched from it yet.");
    assert!(v.items.iter().all(|i| i.source == "CachyOS news"), "the other feed still works");
    assert_eq!(failure_line(&[], now()), None);
    assert_eq!(
        failure_line(&[("A", Some(now() - 120), FailReason::Unreachable), ("B", None, FailReason::Unreachable)], now()).unwrap(),
        "Could not reach the news just now. What is shown from A was fetched 2 minutes ago; nothing has been fetched from B yet."
    );
}

#[test]
fn a_failed_try_is_not_repeated_within_thirty_minutes_either() {
    let rig = Rig::new();
    rig.fetcher.answer(ARCH_URL, Err("offline".into()));
    rig.fetcher.answer(CACHY_URL, Err("offline".into()));
    let news = rig.news();
    news.view(now(), false).unwrap();
    news.view(now() + 120, false).unwrap();
    assert_eq!(rig.fetcher.calls().len(), 2, "no hammering an address that does not answer");
    rig.fetcher.answer(ARCH_URL, Ok(fixture("arch-rss.xml")));
    let v = news.view(now() + 130, true).unwrap();
    assert_eq!(rig.fetcher.calls().len(), 4);
    assert!(v.failure.unwrap().contains("CachyOS news"));
}

#[test]
fn an_answer_that_is_not_a_feed_counts_as_a_failure_and_changes_nothing() {
    let rig = Rig::new();
    let news = rig.news();
    news.view(now(), false).unwrap();
    rig.fetcher.answer(ARCH_URL, Ok(b"<html><body>Captive portal login</body></html>".to_vec()));
    let v = news.view(now() + REFETCH_S, false).unwrap();
    assert!(v.failure.unwrap().to_lowercase().contains("the answer from arch linux news did not look like a news feed"));
    assert!(v.items.iter().any(|i| i.source == "Arch Linux news"), "the earlier news stays");
}

#[test]
fn only_the_two_constant_addresses_are_ever_requested() {
    let rig = Rig::new();
    let news = rig.news();
    for i in 0..5 {
        news.view(now() + i * REFETCH_S, i % 2 == 0).unwrap();
    }
    let mut seen = rig.fetcher.calls();
    seen.sort();
    seen.dedup();
    assert_eq!(seen, [ARCH_URL, CACHY_URL]);
}

#[test]
fn a_tampered_cache_file_is_cut_and_its_links_checked_again() {
    let rig = Rig::new();
    let dir = rig.dir.path().join("state");
    std::fs::create_dir_all(&dir).unwrap();
    let huge = "x".repeat(200_000);
    let bad = serde_json::json!({
        "arch": { "fetched_at": now(), "items": [
            { "source": "Fake source", "title": huge, "date_s": now() - 60, "excerpt": huge, "link": "https://evil.example/x", "needs_action": true },
            { "source": "S", "title": "ok", "date_s": now() - 60, "excerpt": "e", "link": "https://archlinux.org/news/ok/", "needs_action": false },
            { "source": "S", "title": "", "date_s": null, "excerpt": "", "link": null, "needs_action": false }
        ]},
        "unknown": { "fetched_at": 1, "items": [] }
    });
    std::fs::write(dir.join(CACHE_FILE), bad.to_string()).unwrap();
    let v = rig.news().view(now() + 60, false).unwrap();
    let a: Vec<&Item> = v.items.iter().filter(|i| i.source == "Arch Linux news").collect();
    assert_eq!(a.len(), 2);
    assert!(a[0].title.chars().count() <= 200 || a[1].title.chars().count() <= 200);
    assert!(a.iter().all(|i| i.title.chars().count() <= 200 && i.excerpt.chars().count() <= 600));
    assert!(a.iter().any(|i| i.link.is_none()), "the link to another host is dropped");
    assert!(a.iter().any(|i| i.link.as_deref() == Some("https://archlinux.org/news/ok/")));
    // A file that is not JSON at all is just no cache.
    std::fs::write(dir.join(CACHE_FILE), b"\x00\x01 not json").unwrap();
    assert!(rig.news().view(now() + 60, false).is_ok());
}

#[test]
fn the_cache_file_is_replaced_whole_and_holds_no_html() {
    let rig = Rig::new();
    rig.news().view(now(), false).unwrap();
    let text = std::fs::read_to_string(rig.dir.path().join("state").join(CACHE_FILE)).unwrap();
    assert!(!text.contains("<script") && !text.contains("<p>"), "{text}");
    let tmp: Vec<_> = std::fs::read_dir(rig.dir.path().join("state")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(tmp, [CACHE_FILE], "no temporary file is left behind");
}

// ---- opening a link ----

#[test]
fn open_in_browser_takes_only_a_link_that_was_just_shown_on_a_known_host() {
    let rig = Rig::new();
    let news = rig.news();
    let v = news.view(now(), false).unwrap();
    let link = v.items.iter().find_map(|i| i.link.clone()).unwrap();
    let runner = FakeRunner::new().reply(&["xdg-open"], 0, b"", b"");
    assert!(news.open(&link, &runner).is_ok());
    assert_eq!(runner.calls(), vec![vec!["xdg-open".to_string(), link.clone()]]);
    for bad in ["https://evil.example/x", "http://archlinux.org/news/mirror-announcement/", "https://archlinux.org/news/not-listed/", "-flag", "file:///etc/passwd", ""] {
        assert!(news.open(bad, &runner).is_err(), "{bad}");
    }
    assert_eq!(runner.calls().len(), 1);
}

#[test]
fn open_refuses_a_shown_link_whose_host_is_not_on_the_list() {
    let rig = Rig::new();
    let news = rig.news();
    news.view(now(), false).unwrap();
    // Even if the shown list were wrong, the host is checked again at the moment of opening.
    lock(&news.shown).push("https://evil.example/x".into());
    assert!(news.open("https://evil.example/x", &FakeRunner::new().reply(&["xdg-open"], 0, b"", b"")).is_err());
}

// ---- way back ----

fn listing(snaps: Vec<crate::snapshots::SnapView>, loaded_at: i64, out_of_date: bool) -> ListingView {
    ListingView { config: "root".into(), configs: vec!["root".into()], loaded_at, out_of_date, delete_off: None, snaps }
}

fn snap(number: u64, time_s: Option<i64>) -> crate::snapshots::SnapView {
    crate::snapshots::SnapView { number, kind: "single", label: "Single".into(), time_s, description: String::new(), pair: None, kept: false, locked: false, used_bytes: None }
}

#[test]
fn way_back_never_claims_what_was_not_read() {
    let w = way_back(None, now());
    assert_eq!(w, WayBack { text: "Open Snapshots to see your way back.".into(), known: false });
    assert!(!w.text.to_lowercase().contains("no snapshot"));
}

#[test]
fn way_back_states_the_newest_snapshot_and_when_it_was_listed() {
    let l = listing(vec![snap(1, Some(now() - 5 * 86_400)), snap(2, Some(now() - 2 * 86_400)), snap(3, None)], now() - 3600, false);
    let w = way_back(Some(&l), now());
    assert!(w.known);
    assert_eq!(w.text, "The newest snapshot was taken 2 days ago (as listed when you last opened Snapshots, 1 hour ago).");
    let old = way_back(Some(&listing(vec![snap(1, Some(now() - 600))], now() - 3600, true)), now());
    assert!(old.text.ends_with("It may have changed since."), "{}", old.text);
}

#[test]
fn way_back_says_none_only_for_a_list_that_was_read_and_was_empty() {
    let w = way_back(Some(&listing(vec![], now() - 7200, false)), now());
    assert!(w.known);
    assert_eq!(w.text, "No snapshot was listed when you last opened Snapshots, 2 hours ago. Open Snapshots to take one before you update.");
    let undated = way_back(Some(&listing(vec![snap(1, None)], now(), false)), now());
    assert!(undated.text.starts_with("1 snapshots were listed") && !undated.text.contains("No snapshot"), "{}", undated.text);
}

#[test]
fn ages_are_in_plain_words() {
    assert_eq!(age_words(10), "a moment");
    assert_eq!(age_words(120), "2 minutes");
    assert_eq!(age_words(3600), "1 hour");
    assert_eq!(age_words(3 * 3600), "3 hours");
    assert_eq!(age_words(86_400 * 5), "5 days");
    assert_eq!(age_words(-5), "a moment");
}

// ---- fix round 1 ----

#[test]
fn the_real_shaped_cachyos_feed_keeps_its_links() {
    let items = parse_feed("CachyOS news", "cachyos.org", &fixture("cachy-rss.xml"));
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].link.as_deref(), Some("https://cachyos.org/blog/example-release/"));
    assert!(items[0].needs_action, "Before updating");
    assert_eq!(items[0].date_s, Some(utc("2026-12-09T10:00:00Z")));
    assert_eq!(FEEDS[1].url, "https://cachyos.org/rss.xml");
}

#[test]
fn only_a_document_whose_root_is_a_feed_counts_as_one() {
    assert!(feed::looks_like_feed("<?xml version=\"1.0\"?><!-- c --><rss version=\"2.0\"><channel/></rss>"));
    assert!(feed::looks_like_feed("\u{feff}  \n<feed xmlns=\"http://www.w3.org/2005/Atom\"></feed>"));
    assert!(feed::looks_like_feed("<rdf:RDF></rdf:RDF>"));
    let html = String::from_utf8(fixture("not-found.html")).unwrap();
    assert!(!feed::looks_like_feed(&html), "an HTML page that mentions the tags");
    for bad in ["", "plain text <rss>", "<html><rss></rss></html>", "<![CDATA[<rss>]]>", "</rss>", "<!DOCTYPE html><html></html>"] {
        assert!(!feed::looks_like_feed(bad), "{bad:?}");
    }
}

#[test]
fn an_html_answer_is_named_as_not_a_feed_for_that_source_and_never_an_all_clear() {
    let rig = Rig::new();
    rig.fetcher.answer(CACHY_URL, Ok(fixture("not-found.html")));
    let v = rig.news().view(now(), false).unwrap();
    let f = v.failure.unwrap();
    assert!(f.starts_with("Could not read all the news just now."), "{f}");
    assert!(f.contains("The answer from CachyOS news did not look like a news feed") && f.contains("nothing has been fetched from it yet"), "{f}");
    assert_eq!(v.unread_sources, ["CachyOS news"]);
    assert_eq!(v.read_sources, ["Arch Linux news"]);
}

#[test]
fn nothing_read_at_all_gives_no_sources_to_vouch_for() {
    let rig = Rig::new();
    rig.fetcher.answer(ARCH_URL, Err("offline".into()));
    rig.fetcher.answer(CACHY_URL, Err("offline".into()));
    let v = rig.news().view(now(), false).unwrap();
    assert!(v.items.is_empty() && v.read_sources.is_empty());
    assert_eq!(v.unread_sources.len(), 2);
    assert!(v.failure.unwrap().starts_with("Could not reach the news just now."));
}

#[test]
fn a_too_large_answer_is_named() {
    let rig = Rig::new();
    rig.fetcher.answer(ARCH_URL, Err(fetch::ERR_TOO_LARGE.into()));
    let f = rig.news().view(now(), false).unwrap().failure.unwrap();
    assert!(f.contains("Arch Linux news sent too much to read"), "{f}");
}

#[test]
fn a_unicode_space_inside_a_tag_does_not_panic() {
    for sp in ["\u{a0}", "\u{2028}", "\u{3000}", "\u{85}", "\u{200b}"] {
        let doc = format!("<rss><channel><item><title>t</title><description><p{sp}class=\"x\">Hi</p{sp}> <a{sp}href='u'>l</a{sp}></description><link{sp}x=y>https://archlinux.org/a/</link></item></channel></rss>");
        let items = parse_feed("S", "archlinux.org", doc.as_bytes());
        assert_eq!(items.len(), 1, "{sp:?}");
        assert!(items[0].excerpt.contains("Hi"));
    }
    // The exact case from the review.
    let _ = parse_feed("S", "archlinux.org", "<p\u{a0}class=\"y\">".as_bytes());
    assert_eq!(plain_text("a\u{a0}b<p\u{a0}class=x>c"), "a b c");
}

/// A tiny deterministic generator, so a failure can be repeated.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

#[test]
fn the_parser_survives_thousands_of_mutated_and_random_inputs() {
    let seeds: Vec<Vec<u8>> = ["arch-rss.xml", "cachy-atom.xml", "cachy-rss.xml", "hostile-bomb.xml", "not-found.html"].iter().map(|n| fixture(n)).collect();
    let bits: [&str; 22] = ["<", ">", "&", ";", "&#", "&#x", "<![CDATA[", "]]>", "<!--", "-->", "<?", "?>", "\u{a0}", "\u{2028}", "\u{3000}", "é", "\"", "'", "/", "=", "<script>", "</item>"];
    let mut rng = Lcg(0x5eed_1234);
    let mut inputs: Vec<Vec<u8>> = Vec::new();
    for i in 0..4000 {
        let mut b = if i % 5 == 0 {
            (0..rng.below(600)).map(|_| rng.next() as u8).collect::<Vec<u8>>()
        } else {
            seeds[rng.below(seeds.len())].clone()
        };
        for _ in 0..rng.below(12) {
            let at = if b.is_empty() { 0 } else { rng.below(b.len()) };
            match rng.below(4) {
                0 if !b.is_empty() => b[at] = rng.next() as u8,
                1 if !b.is_empty() => {
                    b.remove(at);
                }
                2 => {
                    let bit = bits[rng.below(bits.len())].as_bytes();
                    for (k, x) in bit.iter().enumerate() {
                        b.insert((at + k).min(b.len()), *x);
                    }
                }
                _ => b.truncate(at),
            }
        }
        inputs.push(b);
    }
    for b in &inputs {
        let items = parse_feed("S", "archlinux.org", b);
        assert!(items.len() <= 50);
        for it in &items {
            assert!(it.title.chars().count() <= 200 && it.excerpt.chars().count() <= 600);
        }
        let text = String::from_utf8_lossy(b);
        let _ = feed::looks_like_feed(&text);
        let _ = plain_text(&text);
        let _ = decode_entities(&text);
        let _ = parse_date(&text);
        let _ = https_host(&text);
    }
}

#[test]
fn a_long_run_of_ampersands_is_read_in_linear_time() {
    let t = std::time::Instant::now();
    let _ = decode_entities(&"&".repeat(MAX_DOC));
    let _ = plain_text(&"&<script>".repeat(5000));
    assert!(t.elapsed() < std::time::Duration::from_secs(2), "{:?}", t.elapsed());
}

#[test]
fn both_feeds_share_one_twelve_second_deadline_and_are_asked_at_the_same_time() {
    let rig = Rig::new();
    *rig.fetcher.delay.lock().unwrap() = Duration::from_millis(300);
    let t = std::time::Instant::now();
    rig.news().view(now(), false).unwrap();
    assert!(t.elapsed() < Duration::from_millis(550), "asked one after the other: {:?}", t.elapsed());
    let budgets = rig.fetcher.budgets.lock().unwrap().clone();
    assert_eq!(budgets.len(), 2);
    assert!(budgets.iter().all(|b| *b <= super::fetch::DEADLINE && *b > Duration::from_secs(11)), "{budgets:?}");
    assert_eq!(super::fetch::DEADLINE, Duration::from_secs(12));
}

#[test]
fn a_failed_source_is_named_even_when_the_other_is_fresh_and_a_cached_one_says_its_age() {
    let line = failure_line(&[("CachyOS news", Some(now() - 2 * 86_400), FailReason::Unreachable)], now()).unwrap();
    assert_eq!(line, "Could not read all the news just now. CachyOS news could not be reached, and what is shown from it was fetched 2 days ago.");
}

#[test]
fn the_updates_box_and_the_news_card_read_the_last_update_from_the_same_log_before_any_check() {
    let rig = Rig::new();
    let log = rig.dir.path().join("pacman.log");
    std::fs::write(&log, include_str!("../../../tests/fixtures/pacman/pacman-log.txt")).unwrap();
    let news = News::new(rig.fetcher.clone(), rig.dir.path().join("news.json"), log.clone());
    let from_news = news.last_full_update();
    let updates = crate::updates::Updates::new(Arc::new(FakeRunner::default()), log, rig.dir.path().join("no-paru"));
    assert!(from_news.is_some());
    assert_eq!(updates.view(from_news.unwrap() + 12 * 86_400).last_update_s, from_news, "no check has run yet, and it is not 'unknown'");
}
