//! Which processes own a window, from `hyprctl clients -j` (read-only). Anything unexpected means
//! "unknown" (`None`), never a guess and never a panic.

use crate::runner::Runner;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

pub trait WindowSource: Send + Sync {
    /// The process ids that own a window, or `None` when the desktop cannot say.
    fn window_pids(&self) -> Option<HashSet<u32>>;
}

/// The answer is not trusted past this size.
const MAX_BYTES: usize = 4 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(2);

/// `hyprctl clients -j`: the pids of mapped windows (hidden ones, on other workspaces, still count).
/// `None` when the text is not a list of windows.
pub fn parse_window_pids(text: &str) -> Option<HashSet<u32>> {
    if text.len() > MAX_BYTES {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(text.trim()).ok()?;
    let list = v.as_array()?;
    Some(
        list.iter()
            .filter(|c| c.get("mapped").and_then(|m| m.as_bool()).unwrap_or(true))
            .filter_map(|c| c.get("pid")?.as_i64())
            .filter(|p| *p > 1 && *p <= i64::from(u32::MAX))
            .map(|p| p as u32)
            .collect(),
    )
}

pub struct HyprWindows {
    runner: Arc<dyn Runner>,
}

impl HyprWindows {
    pub fn new(runner: Arc<dyn Runner>) -> Self {
        Self { runner }
    }
}

impl WindowSource for HyprWindows {
    /// One read-only call that is stopped after two seconds (hyprctl is a child this call starts).
    fn window_pids(&self) -> Option<HashSet<u32>> {
        let out = self.runner.run_timeout(&[crate::games::HYPRCTL.to_string(), "clients".into(), "-j".into()], TIMEOUT).ok()?;
        (out.status == 0 && out.stdout.len() <= MAX_BYTES).then(|| parse_window_pids(&String::from_utf8_lossy(&out.stdout))).flatten()
    }
}
