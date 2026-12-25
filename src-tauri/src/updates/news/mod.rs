//! "Read before you update": news from the Arch Linux and CachyOS feeds that matters before a system update.
//! Fetched only when the owner opens the Updates view or presses "Check again", at most every 30 minutes, with a
//! size limit and a timeout; cached on disk so a failed fetch still shows what was last read. The text is plain
//! text only (nothing is ever rendered as markup or followed). Nothing is fetched here but the two feed addresses.

pub mod feed;
pub mod fetch;

pub use fetch::{Fetcher, UreqFetcher};

use crate::runner::Runner;
use crate::snapshots::ListingView;
use crate::worker::Flight;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

pub struct Feed {
    pub id: &'static str,
    pub source: &'static str,
    pub url: &'static str,
}

/// The only two addresses Lunaris ever fetches.
pub const FEEDS: [Feed; 2] = [
    Feed { id: "arch", source: "Arch Linux news", url: "https://archlinux.org/feeds/news/" },
    Feed { id: "cachyos", source: "CachyOS news", url: "https://cachyos.org/rss.xml" },
];
/// The hosts a link may point at (and the only ones that are fetched or opened).
pub const ALLOWED_HOSTS: [&str; 2] = ["archlinux.org", "cachyos.org"];
pub const CACHE_FILE: &str = "news-cache.json";
/// A feed is asked for again no sooner than this (unless "Check again").
pub const REFETCH_S: i64 = 30 * 60;
/// With no known last full system update, news from this many days is shown.
pub const DEFAULT_DAYS: i64 = 30;
pub const MAX_SHOWN: usize = 12;
const KEEP_PER_FEED: usize = 50;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub source: String,
    pub title: String,
    /// When it was published (seconds since 1970); `None` when the feed gave no usable date.
    pub date_s: Option<i64>,
    /// Plain text, at most 600 characters.
    pub excerpt: String,
    /// An `https` link on the feed's own host, or none.
    pub link: Option<String>,
    pub needs_action: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NewsView {
    pub items: Vec<Item>,
    /// Which news is shown: since the last system update, or the last 30 days.
    pub scope: String,
    /// "Could not reach the news just now..." with the age of what is shown; none when everything worked.
    pub failure: Option<String>,
    /// The oldest successful fetch among the feeds (what the card is as old as); none when nothing was ever fetched.
    pub fetched_at: Option<i64>,
    /// The sources that have something to show (read now, or earlier and kept).
    pub read_sources: Vec<String>,
    /// The sources that were never read successfully: nothing is known about them.
    pub unread_sources: Vec<String>,
}

/// Why a feed could not be read this time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailReason {
    Unreachable,
    NotFeed,
    TooLarge,
}

fn reason_of(e: &str) -> FailReason {
    if e == fetch::ERR_TOO_LARGE {
        FailReason::TooLarge
    } else if e == NOT_A_FEED {
        FailReason::NotFeed
    } else {
        FailReason::Unreachable
    }
}

const NOT_A_FEED: &str = "not a feed";

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct WayBack {
    pub text: String,
    /// Whether the text states something the PC told us (a list was read this session), or only points to Snapshots.
    pub known: bool,
}

// ---- words and checks ----

/// Whether a title or text asks the reader to do something by hand.
pub const ACTION_WORDS: [&str; 11] = [
    "manual intervention",
    "requires manual",
    "require manual",
    "manual action",
    "action required",
    "action needed",
    "intervention required",
    "intervention needed",
    "before upgrading",
    "before updating",
    "before you upgrade",
];

pub fn needs_action(title: &str, body: &str) -> bool {
    let t = format!("{title} {body}").to_lowercase();
    ACTION_WORDS.iter().any(|w| t.contains(w)) || t.contains("before you update")
}

/// The host of a well-formed `https` address, lower-cased; `None` for anything else (another scheme, a user name
/// in the address, a port other than 443, spaces or control characters, an unusual host name).
pub fn https_host(url: &str) -> Option<String> {
    let rest = url.get(..8).filter(|s| s.eq_ignore_ascii_case("https://")).map(|_| &url[8..])?;
    if url.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\') {
        return None;
    }
    let auth = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    if auth.contains('@') {
        return None;
    }
    let host = match auth.rsplit_once(':') {
        Some((h, "443")) => h,
        Some(_) => return None,
        None => auth,
    };
    let ok = !host.is_empty()
        && host.len() <= 253
        && !host.starts_with(['.', '-'])
        && !host.ends_with(['.', '-'])
        && !host.contains("..")
        && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    ok.then(|| host.to_ascii_lowercase())
}

/// "a moment", "5 minutes", "3 hours", "2 days": how old something is, in plain words.
pub fn age_words(secs: i64) -> String {
    let s = secs.max(0);
    let plural = |n: i64, unit: &str| format!("{n} {unit}{}", if n == 1 { "" } else { "s" });
    if s < 90 {
        "a moment".into()
    } else if s < 3600 {
        plural(((s + 30) / 60).min(59), "minute")
    } else if s < 36 * 3600 {
        plural((s + 1800) / 3600, "hour")
    } else {
        plural((s + 43_200) / 86_400, "day")
    }
}

/// The failure line: names what went wrong for each source, what is shown from it and how old that is.
/// Nothing is claimed that is not known.
pub fn failure_line(failed: &[(&str, Option<i64>, FailReason)], now_s: i64) -> Option<String> {
    if failed.is_empty() {
        return None;
    }
    // Every source failed, all for the same plain reason: one short sentence. Otherwise each failed source is named.
    let all_unreachable = failed.len() >= FEEDS.len() && failed.iter().all(|f| f.2 == FailReason::Unreachable);
    let clauses: Vec<String> = failed
        .iter()
        .map(|(source, at, why)| {
            let of = if all_unreachable { source.to_string() } else { "it".to_string() };
            let shown = match at {
                Some(t) => format!("what is shown from {of} was fetched {} ago", age_words(now_s - t)),
                None => format!("nothing has been fetched from {of} yet"),
            };
            match why {
                FailReason::Unreachable if all_unreachable => shown,
                FailReason::Unreachable => format!("{source} could not be reached, and {shown}"),
                FailReason::NotFeed => format!("the answer from {source} did not look like a news feed, and {shown}"),
                FailReason::TooLarge => format!("{source} sent too much to read, and {shown}"),
            }
        })
        .collect();
    let joined = clauses.join("; ");
    let mut c = joined.chars();
    let first = c.next().map(|f| f.to_uppercase().collect::<String>()).unwrap_or_default();
    let head = if all_unreachable {
        "Could not reach the news just now."
    } else if failed.len() < FEEDS.len() {
        "Could not read all the news just now."
    } else {
        "Could not read the news just now."
    };
    Some(format!("{head} {first}{}.", c.as_str()))
}

/// The news that counts: published after `cutoff_s`, or without a usable date; newest first, undated last.
/// A date more than a day ahead of the clock is not believed (counts as no date).
pub fn select(mut all: Vec<Item>, cutoff_s: i64, now_s: i64) -> Vec<Item> {
    for it in &mut all {
        if it.date_s.is_some_and(|d| d > now_s + 86_400) {
            it.date_s = None;
        }
    }
    all.retain(|it| it.date_s.is_none_or(|d| d > cutoff_s));
    all.sort_by(|a, b| match (a.date_s, b.date_s) {
        (Some(x), Some(y)) => y.cmp(&x),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
    all.truncate(MAX_SHOWN);
    all
}

/// "Way back": only what was read from the snapshot tool this session (reading it needs the password, which is
/// asked on the Snapshots page, never here). Without that, a pointer to the page and no claim at all.
pub fn way_back(listing: Option<&ListingView>, now_s: i64) -> WayBack {
    let Some(l) = listing else {
        return WayBack { text: "Open Snapshots to see your way back.".into(), known: false };
    };
    let when = format!("when you last opened Snapshots, {} ago", age_words(now_s - l.loaded_at));
    let stale = if l.out_of_date { " It may have changed since." } else { "" };
    match l.snaps.iter().filter_map(|s| s.time_s).max() {
        Some(t) => WayBack { text: format!("The newest snapshot was taken {} ago (as listed {when}).{stale}", age_words(now_s - t)), known: true },
        None if l.snaps.is_empty() => WayBack { text: format!("No snapshot was listed {when}. Open Snapshots to take one before you update.{stale}"), known: true },
        None => WayBack { text: format!("{} snapshots were listed {when}, none with a date. Open Snapshots to look.{stale}", l.snaps.len()), known: true },
    }
}

// ---- the cache ----

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Cached {
    fetched_at: i64,
    items: Vec<Item>,
}

type CacheFile = BTreeMap<String, Cached>;

/// The file is only trusted as far as it parses: every field is cut to its limit and every link checked again.
fn clean_cached(feed: &Feed, c: Cached) -> Cached {
    let host = https_host(feed.url).unwrap_or_default();
    let items = c
        .items
        .into_iter()
        .take(KEEP_PER_FEED)
        .filter_map(|it| {
            let title = feed::limit_chars(&feed::collapse(&it.title), feed::TITLE_CHARS);
            (!title.is_empty()).then(|| Item {
                source: feed.source.to_string(),
                title,
                date_s: it.date_s,
                excerpt: feed::limit_chars(&feed::collapse(&it.excerpt), feed::EXCERPT_CHARS),
                link: it.link.filter(|l| l.len() <= 500 && https_host(l).as_deref() == Some(host.as_str())),
                needs_action: it.needs_action,
            })
        })
        .collect();
    Cached { fetched_at: c.fetched_at, items }
}

#[derive(Default)]
struct Inner {
    loaded: bool,
    cache: CacheFile,
    /// Per feed: when it was last asked for, and whether that failed. Kept in memory only.
    attempt: HashMap<&'static str, (i64, Option<FailReason>)>,
}

pub struct News {
    fetcher: Arc<dyn Fetcher>,
    cache_path: PathBuf,
    log_path: PathBuf,
    flight: Arc<AtomicBool>,
    inner: Mutex<Inner>,
    /// The links of the items last shown: the only ones "Open in browser" accepts.
    shown: Mutex<Vec<String>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl News {
    pub fn new(fetcher: Arc<dyn Fetcher>, cache_path: PathBuf, pacman_log: PathBuf) -> News {
        News { fetcher, cache_path, log_path: pacman_log, flight: Arc::new(AtomicBool::new(false)), inner: Mutex::new(Inner::default()), shown: Mutex::new(Vec::new()) }
    }

    fn load(&self, inner: &mut Inner) {
        if inner.loaded {
            return;
        }
        inner.loaded = true;
        let Ok(text) = std::fs::read_to_string(&self.cache_path) else { return };
        let file: CacheFile = serde_json::from_str(&text).unwrap_or_default();
        for f in &FEEDS {
            if let Some(c) = file.get(f.id) {
                inner.cache.insert(f.id.to_string(), clean_cached(f, c.clone()));
            }
        }
    }

    fn save(&self, cache: &CacheFile) {
        if let Ok(body) = serde_json::to_vec(cache) {
            let _ = crate::history::ring::save_bytes(&self.cache_path, &body);
        }
    }

    /// When the last full system update finished, from the package log; `None` when the log cannot say.
    pub fn last_full_update(&self) -> Option<i64> {
        let text = super::pacmanlog::read_tail(&self.log_path, super::pacmanlog::TAIL_BYTES)?;
        super::pacmanlog::parse_log(&text).last_full_update
    }

    /// The news card's data. Runs the network on the caller's worker, never holds a lock while fetching, and
    /// refuses to start a second look while one is running. `force` ("Check again") ignores the 30 minutes.
    pub fn view(&self, now_s: i64, force: bool) -> Result<NewsView, String> {
        let Some(_flight) = Flight::take(&self.flight) else {
            return Err("The news is being read right now. Give it a moment.".into());
        };
        let mut due: Vec<&Feed> = Vec::new();
        {
            let mut g = lock(&self.inner);
            self.load(&mut g);
            for f in &FEEDS {
                let last = g.attempt.get(f.id).map(|a| a.0).into_iter().chain(g.cache.get(f.id).map(|c| c.fetched_at)).max();
                // A clock that went backwards counts as due.
                if force || last.is_none_or(|t| now_s < t || now_s - t >= REFETCH_S) {
                    due.push(f);
                }
            }
        }
        // One overall deadline for everything asked of the network here; the two feeds are asked at the same time.
        let started = std::time::Instant::now();
        let results: Vec<(&Feed, Result<Vec<Item>, String>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = due
                .iter()
                .map(|f| {
                    let fetcher = &self.fetcher;
                    (*f, scope.spawn(move || {
                        let left = fetch::DEADLINE.saturating_sub(started.elapsed());
                        let host = https_host(f.url).unwrap_or_default();
                        fetcher.get(f.url, left).and_then(|bytes| {
                            let doc = String::from_utf8_lossy(&bytes[..bytes.len().min(feed::MAX_DOC)]).into_owned();
                            if !feed::looks_like_feed(&doc) {
                                return Err(NOT_A_FEED.to_string());
                            }
                            Ok(feed::parse_feed(f.source, &host, doc.as_bytes()))
                        })
                    }))
                })
                .collect();
            handles.into_iter().map(|(f, h)| (f, h.join().unwrap_or_else(|_| Err("the read stopped unexpectedly".into())))).collect()
        });
        for (f, result) in results {
            let snapshot = {
                let mut g = lock(&self.inner);
                match result {
                    Ok(items) => {
                        g.cache.insert(f.id.to_string(), Cached { fetched_at: now_s, items });
                        g.attempt.insert(f.id, (now_s, None));
                        Some(g.cache.clone())
                    }
                    Err(e) => {
                        g.attempt.insert(f.id, (now_s, Some(reason_of(&e))));
                        None
                    }
                }
            };
            if let Some(c) = snapshot {
                self.save(&c);
            }
        }
        let (all, failed, oldest, read_sources, unread_sources) = {
            let g = lock(&self.inner);
            let mut all = Vec::new();
            let mut failed: Vec<(&str, Option<i64>, FailReason)> = Vec::new();
            let mut times = Vec::new();
            let (mut read, mut unread) = (Vec::new(), Vec::new());
            for f in &FEEDS {
                let cached = g.cache.get(f.id);
                if let Some(c) = cached {
                    all.extend(c.items.iter().cloned());
                    times.push(c.fetched_at);
                    read.push(f.source.to_string());
                } else {
                    unread.push(f.source.to_string());
                }
                if let Some(why) = g.attempt.get(f.id).and_then(|a| a.1) {
                    failed.push((f.source, cached.map(|c| c.fetched_at), why));
                }
            }
            (all, failed, times.into_iter().min(), read, unread)
        };
        let last_update = self.last_full_update().filter(|t| *t <= now_s);
        let (cutoff, scope) = match last_update {
            // The day is counted as the Updates box counts it, so that one update never has two ages on one page.
            Some(t) => (t, format!("News since your last full system update, {}.", match crate::timeutil::days_ago(t, now_s, &crate::timeutil::local_offset_s) {
                0 => "today".to_string(),
                1 => "1 day ago".to_string(),
                n => format!("{n} days ago"),
            })),
            None => (now_s - DEFAULT_DAYS * 86_400, format!("News from the last {DEFAULT_DAYS} days. Lunaris could not tell when you last updated the system.")),
        };
        let items = select(all, cutoff, now_s);
        *lock(&self.shown) = items.iter().filter_map(|i| i.link.clone()).collect();
        Ok(NewsView { items, scope, failure: failure_line(&failed, now_s), fetched_at: oldest, read_sources, unread_sources })
    }

    /// "Open in browser": only a link of the news last shown, still `https` on one of the two hosts. The browser is
    /// started through the system opener and left alone.
    pub fn open(&self, link: &str, runner: &dyn Runner) -> Result<(), String> {
        let on_a_known_host = https_host(link).is_some_and(|h| ALLOWED_HOSTS.contains(&h.as_str()));
        if !on_a_known_host || !lock(&self.shown).iter().any(|l| l == link) {
            return Err("That link is not one Lunaris will open.".into());
        }
        runner.spawn_detached(&["xdg-open".to_string(), link.to_string()]).map_err(|_| "The browser could not be started.".to_string())
    }
}

#[cfg(test)]
mod tests;
