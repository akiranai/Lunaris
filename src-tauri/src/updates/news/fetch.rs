//! The only place Lunaris talks to the internet. The two news addresses are constants in `mod.rs`; nothing else
//! is ever requested and no address is ever built from data. The HTTP client sits behind a trait so tests use a fake.

use super::{https_host, ALLOWED_HOSTS};
use std::time::Duration;

/// Fetching one address. The answer is at most `MAX_BODY` bytes.
pub trait Fetcher: Send + Sync {
    /// `budget` is all the time there is left for this address, redirects and reading included.
    fn get(&self, url: &str, budget: Duration) -> Result<Vec<u8>, String>;
}

pub const MAX_BODY: u64 = 512 * 1024;
/// One deadline for everything the news asks of the network in one look (both feeds, asked at the same time).
pub const DEADLINE: Duration = Duration::from_secs(12);
const MAX_REDIRECTS: usize = 3;
/// What `Fetcher::get` answers with when the body went over the limit.
pub const ERR_TOO_LARGE: &str = "too large";

/// `https` only; redirects are followed by hand, and only to the same host; no proxy from the environment;
/// the time left of the 12-second look for everything together; the body is read at most `MAX_BODY` bytes (the limit is enforced while reading).
pub struct UreqFetcher {
    agent: ureq::Agent,
}

impl UreqFetcher {
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(DEADLINE))
            .max_redirects(0)
            .https_only(true)
            .proxy(None)
            .http_status_as_error(false)
            .user_agent("Lunaris")
            .build();
        Self { agent: ureq::Agent::new_with_config(config) }
    }
}

impl Default for UreqFetcher {
    fn default() -> Self {
        Self::new()
    }
}

/// Where a redirect to `location` leads, given the host of the request: an absolute `https` address on that same
/// host, or a path on it. Anything else (another host, plain `http`, a scheme-relative address) is refused.
pub fn redirect_target(host: &str, location: &str) -> Result<String, String> {
    let next = if location.starts_with('/') && !location.starts_with("//") {
        format!("https://{host}{location}")
    } else {
        location.to_string()
    };
    match https_host(&next) {
        Some(h) if h == host => Ok(next),
        _ => Err("the address pointed somewhere else".into()),
    }
}

impl Fetcher for UreqFetcher {
    fn get(&self, url: &str, budget: Duration) -> Result<Vec<u8>, String> {
        let host = https_host(url).filter(|h| ALLOWED_HOSTS.contains(&h.as_str())).ok_or_else(|| "that address is not allowed".to_string())?;
        let mut current = url.to_string();
        // The whole budget, redirects included.
        let started = std::time::Instant::now();
        for _ in 0..=MAX_REDIRECTS {
            let left = budget.min(DEADLINE).checked_sub(started.elapsed()).filter(|d| !d.is_zero()).ok_or_else(|| "the answer took too long".to_string())?;
            let mut resp = self.agent.get(&current).config().timeout_global(Some(left)).build().header("Accept", "application/rss+xml, application/atom+xml, application/xml, text/xml").call().map_err(|e| format!("the request failed ({e})"))?;
            let status = resp.status().as_u16();
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let loc = resp.headers().get("location").and_then(|v| v.to_str().ok()).ok_or_else(|| "a redirect without a place to go".to_string())?;
                current = redirect_target(&host, loc)?;
                continue;
            }
            if status != 200 {
                return Err(format!("the server answered {status}"));
            }
            return resp.body_mut().with_config().limit(MAX_BODY).read_to_vec().map_err(|e| {
                let t = e.to_string();
                if t.to_lowercase().contains("limit") || t.to_lowercase().contains("exceed") { ERR_TOO_LARGE.to_string() } else { format!("the answer could not be read ({t})") }
            });
        }
        Err("too many redirects".into())
    }
}
