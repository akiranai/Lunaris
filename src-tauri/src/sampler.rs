//! The sampling loop: one thread reads the machine, keeps the latest sample
//! and a short history, tells subscribers, and (only while the window is
//! visible) sends each sample to the window.

use crate::sample::{Collector, Sample};
use serde::Serialize;
use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};

pub const HISTORY_LEN: usize = 300;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HistoryPoint {
    pub t_ms: i64,
    pub cpu: f32,
    pub gpu: Option<f32>,
}

/// How long to wait between samples.
pub fn pace_for(visible: bool) -> Duration {
    Duration::from_millis(if visible { 1000 } else { 5000 })
}

/// For how many seconds a reading stands in an average: since the one before it. The pace changes when the window goes in
/// and out of sight, and if every reading counted once, the average would be that of the busier part. Over a longer gap (the
/// PC slept) nothing is known, so no reading, and not the first one either, stands for more than one slow round.
pub fn stands_for(last_ms: &mut Option<i64>, now_ms: i64) -> f64 {
    let most = pace_for(false).as_secs_f64();
    last_ms.replace(now_ms).map_or(most, |l| (now_ms - l) as f64 / 1000.0).clamp(0.1, most)
}

type Subscriber = Box<dyn Fn(&Sample) + Send + Sync>;

pub struct Sampler {
    visible: AtomicBool,
    /// Set when the window appears, so the loop does not finish a long idle wait first.
    kick: (Mutex<bool>, Condvar),
    history: Mutex<VecDeque<HistoryPoint>>,
    latest: Mutex<Option<Sample>>,
    subscribers: Mutex<Vec<Subscriber>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

impl Sampler {
    fn new(visible: bool) -> Arc<Self> {
        Arc::new(Self {
            visible: AtomicBool::new(visible),
            kick: (Mutex::new(false), Condvar::new()),
            history: Mutex::new(VecDeque::new()),
            latest: Mutex::new(None),
            subscribers: Mutex::new(Vec::new()),
        })
    }

    pub fn start(app: AppHandle, collector: Collector, visible: bool) -> Arc<Sampler> {
        Self::start_with(collector, visible, move |s| {
            // The main window gets every reading while it shows; with only the mini window up,
            // the hidden main window is left alone.
            use crate::mini::{EmitPlan, ViewState};
            let plan = app.try_state::<Arc<ViewState>>().map_or(EmitPlan::Everyone, |v| v.get().emit_plan());
            match plan {
                EmitPlan::Everyone => {
                    let _ = app.emit("sample", s);
                }
                EmitPlan::MiniOnly => {
                    for label in crate::mini::LABELS {
                        let _ = app.emit_to(label, "sample", s);
                    }
                }
                EmitPlan::Nobody => {}
            }
        })
    }

    /// Like `start`, with the window delivery given as a function.
    pub fn start_with(collector: Collector, visible: bool, emit: impl Fn(&Sample) + Send + 'static) -> Arc<Sampler> {
        let sampler = Self::new(visible);
        let me = sampler.clone();
        std::thread::spawn(move || me.run(collector, emit));
        sampler
    }

    fn run(&self, mut collector: Collector, emit: impl Fn(&Sample)) {
        let mut logged = false;
        loop {
            let began = Instant::now();
            if !self.round(&mut collector, &emit) && !logged {
                logged = true; // once, so a reader that always fails does not flood the log
                eprintln!("lunaris: a sampling round failed; carrying on");
            }
            let (flag, cv) = &self.kick;
            let guard = lock(flag);
            let (mut guard, _) = cv.wait_timeout_while(guard, pace_for(self.visible.load(Ordering::Relaxed)), |kicked| !*kicked).unwrap_or_else(|e| e.into_inner());
            *guard = false;
            drop(guard);
            // In sight again right after a round: loads and rates over a few milliseconds would be noise.
            std::thread::sleep(pace_for(true).saturating_sub(began.elapsed()));
        }
    }

    /// One round: read the machine, record, send to the window if visible.
    /// A panic anywhere in it is caught; returns false if that happened.
    fn round(&self, collector: &mut Collector, emit: &impl Fn(&Sample)) -> bool {
        catch_unwind(AssertUnwindSafe(|| {
            let sample = collector.collect_now(now_ms);
            let shown = self.visible.load(Ordering::Relaxed).then(|| sample.clone());
            self.record(sample);
            // Last, so that what the window asks for with a reading (the alerts that hold) knows that reading too.
            if let Some(s) = shown {
                emit(&s);
            }
        }))
        .is_ok()
    }

    /// Store a finished sample and tell the subscribers. A subscriber that
    /// panics is ignored; it must not stop the readings.
    fn record(&self, sample: Sample) {
        {
            let mut h = lock(&self.history);
            h.push_back(HistoryPoint { t_ms: sample.t_ms, cpu: sample.cpu.load_pct, gpu: sample.gpus.first().and_then(|g| g.load_pct) });
            while h.len() > HISTORY_LEN {
                h.pop_front();
            }
        }
        for f in lock(&self.subscribers).iter() {
            let _ = catch_unwind(AssertUnwindSafe(|| f(&sample)));
        }
        *lock(&self.latest) = Some(sample);
    }

    pub fn is_visible(&self) -> bool {
        self.visible.load(Ordering::Relaxed)
    }

    pub fn set_visible(&self, v: bool) {
        let was = self.visible.swap(v, Ordering::Relaxed);
        if v && !was {
            *lock(&self.kick.0) = true;
            self.kick.1.notify_all();
        }
    }

    /// The last `HISTORY_LEN` points, oldest first.
    pub fn history(&self) -> Vec<HistoryPoint> {
        lock(&self.history).iter().cloned().collect()
    }

    pub fn latest(&self) -> Option<Sample> {
        lock(&self.latest).clone()
    }

    /// `f` is called on the sampling thread after every sample, visible or not.
    /// It must be quick and must not call `subscribe`.
    pub fn subscribe(&self, f: Subscriber) {
        lock(&self.subscribers).push(f);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicUsize;

    fn minimal() -> Collector {
        Collector::new(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sysroot-minimal"), vec![])
    }

    #[test]
    fn pace_depends_on_visibility() {
        assert_eq!(pace_for(true), Duration::from_millis(1000));
        assert_eq!(pace_for(false), Duration::from_millis(5000));
    }

    #[test]
    fn a_reading_stands_for_the_time_since_the_one_before_and_never_for_a_long_gap() {
        let mut last = None;
        assert_eq!([0, 1000, 6000, 3_600_000, 3_601_000, 3_500_000].map(|t| stands_for(&mut last, t)), [5.0, 1.0, 5.0, 5.0, 1.0, 0.1]);
    }

    #[test]
    fn history_keeps_the_last_300_and_latest_is_newest() {
        let s = Sampler::new(false);
        let mut c = minimal();
        for i in 0..(HISTORY_LEN as i64 + 20) {
            s.record(c.collect(i));
        }
        let h = s.history();
        assert_eq!((h.len(), h[0].t_ms, h[HISTORY_LEN - 1].t_ms), (HISTORY_LEN, 20, HISTORY_LEN as i64 + 19));
        assert_eq!(s.latest().unwrap().t_ms, HISTORY_LEN as i64 + 19);
    }

    #[test]
    fn subscribers_hear_every_sample_and_a_panicking_one_is_survived() {
        let s = Sampler::new(false);
        let n = Arc::new(AtomicUsize::new(0));
        s.subscribe(Box::new(|_| panic!("bad subscriber")));
        let n2 = n.clone();
        s.subscribe(Box::new(move |_| {
            n2.fetch_add(1, Ordering::SeqCst);
        }));
        let mut c = minimal();
        s.record(c.collect(1));
        s.record(c.collect(2));
        assert_eq!(n.load(Ordering::SeqCst), 2);
        assert_eq!(s.latest().unwrap().t_ms, 2);
    }

    #[test]
    fn a_panicking_round_is_survived_and_the_next_one_works() {
        let s = Sampler::new(true);
        let mut c = minimal();
        let first = AtomicBool::new(true);
        let emit = |_: &Sample| {
            if first.swap(false, Ordering::SeqCst) {
                panic!("window blew up");
            }
            // The alerts know a reading before the window hears of it.
            assert!(s.latest().is_some());
        };
        assert!(!s.round(&mut c, &emit));
        assert!(s.round(&mut c, &emit));
    }

    #[test]
    fn going_in_and_out_of_sight_takes_no_two_readings_close_together() {
        let s = Sampler::start_with(minimal(), true, |_| {});
        for _ in 0..60 {
            s.set_visible(false);
            std::thread::sleep(Duration::from_millis(20));
            s.set_visible(true);
            std::thread::sleep(Duration::from_millis(20));
        }
        let t: Vec<i64> = s.history().iter().map(|p| p.t_ms).collect();
        assert!((2..=4).contains(&t.len()), "{t:?}");
        assert!(t.windows(2).all(|w| w[1] - w[0] >= 950), "{t:?}");
    }

    #[test]
    fn loop_samples_immediately_and_emits_only_while_visible() {
        let n = Arc::new(AtomicUsize::new(0));
        let n2 = n.clone();
        let s = Sampler::start_with(minimal(), false, move |_| {
            n2.fetch_add(1, Ordering::SeqCst);
        });
        for _ in 0..100 {
            if s.latest().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(s.latest().is_some());
        assert_eq!(n.load(Ordering::SeqCst), 0, "hidden: nothing is sent to the window");
        s.set_visible(true); // wakes the loop at once instead of after the 5 s wait
        for _ in 0..100 {
            if n.load(Ordering::SeqCst) > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(n.load(Ordering::SeqCst), 1);
    }
}
