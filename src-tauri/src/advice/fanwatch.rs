//! What the fans have been doing, for the two fan cards. A small in-memory tracker fed from the
//! sampler's subscription (one cheap pass over a handful of fans per reading, no disk, no
//! command); Advice only asks it for a copy of its conclusions. Its lock is held for nothing
//! but that pass or that copy.
//!
//! A fan is known by its chip and number (two chips can both have a "Fan 1"). One that was never
//! seen turning is never accused: many boards report unconnected headers as 0. One that is no
//! longer in the readings at all did not stop either: its chip or driver went away.
//!
//! Two rules speak of a fan that stands still. The one about heat is below. The other one (version 13) knows from the
//! days before that a fan always turns (`fandays`) and says so after three minutes, whatever the heat, and five after
//! the start or a wake-up; also when it never turned since the start. For the heat rules such a fan is one that was
//! seen turning. Of one fan only one card speaks: the heat's, once it does.
//!
//! When two or more fans of one chip stand still from the same moment on, only the heat rules speak: their sensor, the
//! cable they share or a new quiet mode of the board stopped them, not wear. This cannot hide a single dead fan: it
//! takes a second one of the same chip that stopped within the same seconds after it turned, or that always turns and
//! stood still from the start. A dead fan beside one that rests is told: the resting one stopped at its own moment, and
//! if that was the same by chance, the card comes once the other one turns again. One that was dead before the start
//! did not stop at the start either: how long it stood still is remembered.
//!
//! Many fans stand still on purpose: a graphics card's own (never spoken of here) and those of a
//! board with a quiet mode. A fan named for the processor or a pump is reported whenever its part
//! is hot. Any other one may be the processor's too (many boards name none), so once the processor
//! is so hot that no fan should stand still, each one that does is reported. Below that heat it is
//! said soon of one that was turning at the very heat there is now, the processor's and the graphics
//! card's both (which of the two a board's fan listens to is not known), and of any other one after a
//! quarter of an hour in the warmth. A heat that a fan stood still in and came back from by itself,
//! twice since Lunaris started, is one it rests at: that is not said again, unless it stopped in the warmth and stands
//! still for a quarter of an hour and far longer than it ever did (a worn fan sticks for some minutes, some times over,
//! before it dies; a quiet mode lets a fan stop once things have cooled).

use super::fandays::{self, Reading};
use crate::sample::fanheat::{is_graphics, is_processor, pair, temps_of};
use crate::sample::Sample;
use crate::worker::{self, Flight};
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

/// A part above this with its fan not turning is worth a card.
pub const HOT_C: f32 = 70.0;
/// "Everything is cool" below this.
pub const COOL_C: f32 = 55.0;
/// How long the fan must have stood still in the heat, in seconds.
pub const STOPPED_FOR_S: i64 = 60;
/// The same for a fan that is not named for the processor: a quiet mode may be about to start it again.
pub const RESTED_FOR_S: i64 = 180;
/// No fan should stand still with the processor this hot for a minute, or at the lower one of the two for three.
const TOP_C: f32 = 92.0;
const HIGH_C: f32 = 85.0;
/// The same two for a processor whose own critical heat is known: this far below it, if that is lower.
const TOP_BELOW_CRIT: f32 = 8.0;
const HIGH_BELOW_CRIT: f32 = 15.0;
const HIGH_FOR_S: i64 = 180;
/// Any fan that has stood still this long with a part above `HOT_C` is told, in seconds. The time adds up over dips;
/// time out of the warmth takes a share of itself back, so an idle evening ends it.
pub const WARM_FOR_S: i64 = 900;
const WARM_BACK: i64 = 3;
/// A fan that stands still in the warmth this many times longer than it ever did before it came back is not resting.
const TOO_LONG: i64 = 3;
/// Once said, it stays until it has been out of the warmth for this long.
const WARM_ENDS_S: i64 = 300;
/// Heat is averaged over this long before it says what a fan does at it (a processor's temperature jumps about).
const MEAN_S: i64 = 60;
/// How long a fan must have been turning before its stop in the heat says something, in seconds: longer than a board
/// lets a fan run on after things have cooled.
const STEADY_S: i64 = 300;
/// "The same heat" allows for this many degrees less.
const SAME_C: f32 = 2.0;
/// How long a fan must have run near full speed while everything is cool, in seconds.
pub const LOUD_FOR_S: i64 = 600;
/// "Near full speed": at least this share of the fastest the fan has been seen.
const NEAR_FULL_PCT: u32 = 90;
/// A fan only counts as having a top speed worth speaking of once it has spent time at or below
/// this share of that speed: a fan that never changes speed is not "at full speed".
const VARIED_PCT: u32 = 70;
/// ... at least this long in all (not necessarily in one stretch), in seconds. A fan that only
/// ramped up once at start-up (a few seconds) does not qualify.
pub const SLOW_FOR_S: i64 = 60;
/// The top speed is only trusted after the fan has been watched this long, in seconds.
pub const TRUST_AFTER_S: i64 = 600;
/// Seconds spent are kept in rpm buckets of this size (bounded memory per fan).
const BUCKET_RPM: u32 = 50;
/// One reading never counts for more than this many seconds (a gap in the readings is not time spent).
const MAX_STEP_S: i64 = 30;
/// Most rpm buckets kept per fan (a fan reading wildly would otherwise grow the map).
const MAX_BUCKETS: usize = 400;
/// Readings older than this are not talked about.
const STALE_S: i64 = 120;
/// Fans of one chip that stopped this close together stopped together: they take some seconds to run out.
const SAME_MOMENT_S: i64 = 15;
/// How often what is remembered of the days is written at most. After its first hour a day adds nothing worth writing.
const WRITE_EVERY_S: i64 = 1200;

#[derive(Debug, Clone, PartialEq)]
pub struct StoppedFan {
    pub id: String,
    pub label: String,
    /// What is hot and how hot: the part the fan is named for, else the hotter of the processor and the graphics card.
    pub part: String,
    pub temp_c: f32,
    /// The fan's own name says that it cools the processor.
    pub named: bool,
    /// The part is so hot that no fan should stand still, whatever is known about this one.
    pub very_hot: bool,
    /// Hotter still: said even of a fan that may stand still.
    pub at_top: bool,
    /// All that is known is that it has stood still for `WARM_FOR_S` in the warmth.
    pub long_rest: bool,
    /// Left alone, it is told again when this part is this hot for a minute.
    pub again: (&'static str, f32),
    /// The heat rules speak of it. If not, all there is to say is that it always turned; `part` is then the hottest one.
    pub hot: bool,
    /// It turned every day before it stopped.
    pub always: bool,
    /// The local day it last turned on (see `timeutil::day_of`), when that is not today.
    pub last_day: Option<i64>,
}

/// The two heats in which no fan should stand still.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Limits {
    top: f32,
    high: f32,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { top: TOP_C, high: HIGH_C }
    }
}

impl Limits {
    /// A sensor that gives no critical heat, or one that cannot be meant, changes nothing.
    fn of(crit: Option<f32>) -> Limits {
        let Some(c) = crit.filter(|c| *c > HOT_C) else { return Limits::default() };
        Limits { top: TOP_C.min(c - TOP_BELOW_CRIT).max(HOT_C), high: HIGH_C.min(c - HIGH_BELOW_CRIT).max(HOT_C) }
    }
}

/// What a card calls it.
pub const PROCESSOR: &str = "the processor";

/// What a board's fans can follow. A part that gave hardly a reading counts as 0.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Heat {
    cpu: f32,
    gpu: f32,
}

impl Heat {
    fn hottest(self) -> f32 {
        self.cpu.max(self.gpu)
    }

    fn max(self, o: Heat) -> Heat {
        Heat { cpu: self.cpu.max(o.cpu), gpu: self.gpu.max(o.gpu) }
    }

    /// At least as hot as `o` in both.
    fn reaches(self, o: Heat) -> bool {
        self.cpu >= o.cpu && self.gpu >= o.gpu
    }

    /// A part is warm, and warmer than in `o`.
    fn is_new(self, o: Heat) -> bool {
        [(self.cpu, o.cpu), (self.gpu, o.gpu)].iter().any(|(now, seen)| *now > HOT_C && *now > seen + 1.0)
    }
}

/// The tracker's conclusions at one moment.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FanFact {
    pub stopped: Vec<StoppedFan>,
    pub loud: Vec<String>,
}

impl FanFact {
    /// Leaves out the fans the owner said may stand still (by id), unless the processor gets as hot as it may. The
    /// processor's own fan or pump may only rest while the processor is not warm.
    pub fn without(mut self, quiet: &BTreeMap<String, String>) -> FanFact {
        self.stopped.retain(|f| f.at_top || f.named && f.hot && f.part == PROCESSOR || !quiet.contains_key(&f.id));
        self
    }
}

#[derive(Default)]
struct FanState {
    label: String,
    seen_spinning: bool,
    /// Not seen since Lunaris started, but it turned every day before.
    known: bool,
    max: u32,
    /// When this session first saw it turn, when it last did, and when it was last read at all.
    first_s: i64,
    last_s: i64,
    read_s: i64,
    /// Seconds spent at each speed (bucketed), to tell "ran slower for a while" from "ramped up once".
    spent: BTreeMap<u32, i64>,
    /// Turning without a break since then, or else standing still since then, and whether it was seen to stop.
    turning_since: Option<i64>,
    still_since: Option<i64>,
    fell: bool,
    /// The last reading said something else (this), and was the first to do so: one alone is not believed.
    odd: Option<(i64, bool)>,
    /// The most heat (averaged) it was seen turning at.
    top: Heat,
    /// The heat it was turning at in the minutes before it stopped; gone once things have cooled since.
    before_stop: Option<Heat>,
    /// Its quiet mode, as far as it was seen: the most heat (averaged) of this rest, the most of all those it came back
    /// from to stay, the most that was reached in two of them, and the most heat it started at.
    rest: Heat,
    rested_once: Heat,
    rested_twice: Heat,
    starts_at: Heat,
    /// Whether this rest began in the warmth, the time in the warmth since, and the most in one that it came back from
    /// (counted like `warm`).
    stopped_warm: bool,
    rest_warm: i64,
    longest_rest: i64,
    stopped_since: Option<i64>,
    rested_since: Option<i64>,
    /// Every reading since then was above `HOT_C`, and whether that was so for a minute since it stopped. Averages
    /// alone would speak of fans at rest beside a processor that only jumps into the warmth.
    warm_since: Option<i64>,
    warmed: bool,
    /// Seconds in the warmth, times `WARM_BACK`, and whether that was long enough.
    warm: i64,
    long_rest: bool,
    loud_since: Option<i64>,
    very_hot: bool,
    at_top: bool,
    /// What is hot while it stands still, for the card's words, and whether the fan is named for it.
    part: Option<(String, f32, bool)>,
}

impl FanState {
    /// Seconds this fan has spent at or below the "slow" share of the fastest it has been seen.
    fn slow_secs(&self) -> i64 {
        // A bucket counts as slow only when its fastest possible speed is slow.
        self.spent.iter().filter(|(k, _)| u64::from(**k * BUCKET_RPM + BUCKET_RPM - 1) * 100 <= u64::from(self.max) * u64::from(VARIED_PCT)).map(|(_, s)| *s).sum()
    }

    fn seen(&self) -> bool {
        self.seen_spinning || self.known
    }

    /// Not standing still in the heat.
    fn all_well(&mut self) {
        self.stopped_since = None;
        self.rested_since = None;
        self.very_hot = false;
        self.at_top = false;
        self.long_rest = false;
        self.warm_since = None;
        self.warmed = false;
        self.part = None;
    }

    /// It turns again, and not only for a moment (a loose plug does that): it may rest at that heat. Once is no proof.
    fn came_back(&mut self) {
        let rest = std::mem::take(&mut self.rest);
        let add = |new: f32, once: &mut f32, twice: &mut f32| {
            *twice = twice.max(new.min(*once));
            *once = once.max(new);
        };
        add(rest.cpu, &mut self.rested_once.cpu, &mut self.rested_twice.cpu);
        add(rest.gpu, &mut self.rested_once.gpu, &mut self.rested_twice.gpu);
        self.warm = 0;
        self.longest_rest = self.longest_rest.max(std::mem::take(&mut self.rest_warm));
    }

    /// Counts how long this rest has been in the warmth: true once that is far too long for one.
    fn rests_too_long(&mut self, warm: bool, step: i64) -> bool {
        self.rest_warm = (self.rest_warm + if warm { step * WARM_BACK } else { -step }).max(0);
        self.stopped_warm && self.rest_warm >= (WARM_FOR_S * WARM_BACK).max(self.longest_rest * TOO_LONG)
    }

    /// Counts the seconds it stands still in the warmth.
    fn count_warm(&mut self, warm: bool, step: i64) {
        self.warm = if warm { (self.warm + step * WARM_BACK).min(WARM_FOR_S * WARM_BACK) } else { (self.warm - step).max(0) };
        self.long_rest = self.warm >= WARM_FOR_S * WARM_BACK || self.long_rest && self.warm > WARM_FOR_S * WARM_BACK - WARM_ENDS_S;
    }

    /// It turned (or did not) at `t`: true once that is believed, which takes two readings in a row.
    fn believe(&mut self, turning: bool, t: i64) -> bool {
        let since = if turning { self.turning_since } else { self.still_since };
        if since.is_some() {
            self.odd = None;
            return true;
        }
        let Some((first, _)) = self.odd.filter(|(_, said)| *said == turning) else {
            self.odd = Some((t, turning));
            return false;
        };
        self.odd = None;
        (self.turning_since, self.still_since) = if turning { (Some(first), None) } else { (None, Some(first)) };
        true
    }

    /// The fastest speed seen is a real "full speed": watched long enough, and seen to vary for a while.
    fn max_is_trusted(&self, now_s: i64) -> bool {
        now_s - self.first_s >= TRUST_AFTER_S && self.slow_secs() >= SLOW_FOR_S
    }
}

#[derive(Default)]
struct Inner {
    /// By the fan's id.
    fans: BTreeMap<String, FanState>,
    last_s: Option<i64>,
    /// The last three minutes of readings (processor, graphics card), and the averages over one minute of the last five.
    heat: VecDeque<(i64, [Option<f32>; 2])>,
    means: VecDeque<(i64, Heat)>,
    /// The hottest part of all; the processor and the graphics card with their averages.
    hottest: Option<(String, f32)>,
    days: Days,
}

/// Where the chip of a fan sits, by the fan's id (see `hwmon::place_of`).
type PlaceOf = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// What is remembered of the days before (see `fandays`). Without a file nothing is.
#[derive(Default)]
struct Days {
    file: Option<(PathBuf, PlaceOf)>,
    data: fandays::Data,
    /// Where each fan's chip sits, looked up when the fan comes into the readings.
    places: BTreeMap<String, Option<String>>,
    /// The fans that read 0 and were left out of the readings: since when, and until when.
    left_out: BTreeMap<String, (i64, i64)>,
    /// The fans of another PC were looked for since the start (see `has_room`): once is enough, and it reads many files.
    sorted_out: bool,
    today: i64,
    /// Something was noted since the last write, and something that is worth one.
    noted: bool,
    worth: bool,
}

impl Days {
    /// The fan's memory, begun when it is first read (`new`). In another place or under another name it may be another fan:
    /// nothing is known of that one.
    fn of(&mut self, id: &str, label: &str, new: bool) -> Option<&mut fandays::Fan> {
        let (_, place_of) = self.file.as_ref()?;
        let name = || crate::apps::clean_text(label, 60);
        if !self.places.contains_key(id) {
            let place = place_of(id);
            if self.data.fans.get(id).is_some_and(|f| Some(&f.place) != place.as_ref() || f.label != name()) {
                self.data.fans.remove(id);
            }
            self.places.insert(id.to_string(), place);
        }
        if new && !self.data.fans.contains_key(id) {
            let place = self.places.get(id)?.clone()?;
            if !self.has_room() {
                return None;
            }
            self.data.fans.insert(id.to_string(), fandays::Fan { label: name(), place, ..Default::default() });
        }
        self.data.fans.get_mut(id)
    }

    /// Whether one more fan can be remembered. A table that is full first loses the fans this PC does not have: at the
    /// start they cannot be told from those whose driver comes later, or that were not read while the PC was off.
    fn has_room(&mut self) -> bool {
        if self.data.fans.len() >= fandays::MAX_FANS && !std::mem::replace(&mut self.sorted_out, true) {
            let Some((_, place_of)) = self.file.as_ref() else { return false };
            self.data.fans.retain(|id, f| place_of(id).as_ref() == Some(&f.place));
        }
        self.data.fans.len() < fandays::MAX_FANS
    }

    /// The fan came into the readings, or back after a while: its driver was loaded, or the computer woke up.
    fn arrived(&mut self, id: &str, label: &str, t: i64, turning: bool) {
        self.places.remove(id);
        self.left_out.remove(id);
        if let Some(f) = self.of(id, label, turning) {
            f.arrived(t);
        }
    }

    fn note(&mut self, id: &str, label: &str, r: Reading) {
        let Some(f) = self.of(id, label, r.turning) else { return };
        let worth = f.note(r);
        (self.noted, self.worth) = (true, self.worth || worth);
    }

    fn always(&self, id: &str) -> bool {
        self.data.fans.get(id).is_some_and(|f| f.always(self.today))
    }
}

impl Inner {
    /// Takes in this reading's heat; the averages over the last minute and the last three come back.
    fn mean(&mut self, t: i64, now: [Option<f32>; 2]) -> (Heat, Heat) {
        self.heat.push_back((t, now));
        while self.heat.front().is_some_and(|(at, _)| t - at >= HIGH_FOR_S) {
            self.heat.pop_front();
        }
        while self.means.front().is_some_and(|(at, _)| t - at > STEADY_S) {
            self.means.pop_front();
        }
        // A reading that did not come is left out; when more than half did not, nothing is known.
        let part = |secs: i64, i: usize| {
            let (all, n, sum) = self.heat.iter().rev().take_while(|(at, _)| t - at < secs).fold((0, 0, 0.0), |(all, n, sum), (_, h)| (all + 1, n + i32::from(h[i].is_some()), sum + h[i].unwrap_or(0.0)));
            if n > 0 && n * 2 >= all { sum / n as f32 } else { 0.0 }
        };
        let over = |secs: i64| Heat { cpu: part(secs, 0), gpu: part(secs, 1) };
        (over(MEAN_S), over(HIGH_FOR_S))
    }

    /// Another fan of the same chip stands still from the same moment on, and not because it rests anyway: it was
    /// turning until then, or it always turns.
    fn stopped_together(&self, id: &str, last: i64) -> bool {
        let chip = |id: &str| id.rsplit_once('/').map(|(c, _)| c.to_string());
        let began = |id: &str| self.days.data.fans.get(id).and_then(|f| f.stood).or(self.fans.get(id)?.still_since);
        let Some(at) = began(id) else { return false };
        let others = self.fans.iter().filter(|(o, st)| *o != id && chip(o) == chip(id) && st.read_s == last && st.still_since.is_some());
        others.filter(|(o, st)| st.fell || self.days.always(o)).any(|(o, _)| began(o).is_some_and(|b| (b - at).abs() <= SAME_MOMENT_S))
    }

    /// The hottest part, if it is known that nothing is hotter.
    fn hottest(&self) -> (String, f32) {
        let hot = self.hottest.iter().find(|(_, c)| *c > HOT_C || self.means.back().is_some_and(|(_, h)| h.cpu > 0.0));
        hot.cloned().unwrap_or_default()
    }
}

#[derive(Default)]
pub struct FanWatch {
    inner: Mutex<Inner>,
    limits: Limits,
    pace: Mutex<Option<i64>>,
    flight: Arc<AtomicBool>,
}

impl FanWatch {
    /// `crit`: the critical heat the processor's own sensor names, if it does.
    pub fn new(crit: Option<f32>) -> FanWatch {
        FanWatch { limits: Limits::of(crit), ..Default::default() }
    }

    /// The heat the processor is built for: it holds itself there, so one that is built for less than the top level (89 °C
    /// for some) would never get to it.
    pub fn built_for(mut self, max: Option<f32>) -> FanWatch {
        if let Some(m) = max {
            self.limits.top = self.limits.top.min(m - 2.0).max(self.limits.high);
        }
        self
    }

    /// With what the fans did in the days before, from `file`. `place_of` says where a fan's chip sits.
    pub fn remembering(mut self, file: PathBuf, place_of: PlaceOf) -> FanWatch {
        let g = self.inner.get_mut().unwrap_or_else(|e| e.into_inner());
        g.days = Days { data: fandays::load(&file), file: Some((file, place_of)), ..Default::default() };
        self
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A fan reads 0 and has not turned since the start: an empty header, as a rule, and left out of the readings. Not
    /// when it turned every day before. The collector asks this for each such fan at each reading.
    pub fn expects(&self, id: &str, label: &str, t_ms: i64) -> bool {
        let t = t_ms.div_euclid(1000);
        let mut g = self.lock();
        let days = &mut g.days;
        days.today = crate::timeutil::day_of(t, &crate::timeutil::local_offset_s);
        let (from, to) = days.left_out.entry(id.to_string()).or_insert((t, t));
        if t < *to || t - *to > MAX_STEP_S {
            *from = t;
        }
        let (step, stood) = (t - *to, t - *from);
        *to = t;
        let (always, today) = (days.always(id), days.today);
        let Some(f) = days.of(id, label, !always) else { return false };
        if !always {
            let worth = f.rests(today, step, stood);
            (days.noted, days.worth) = (true, days.worth || worth);
        }
        always
    }

    /// The owner said it may stand still: what it did before says nothing any more, and where it sits is kept.
    pub fn leave(&self, id: &str) {
        let mut g = self.lock();
        let days = &mut g.days;
        days.data.fans.remove(id);
        days.data.left_alone.remove(id);
        if let Some(place) = days.places.get(id).cloned().flatten().filter(|_| days.data.left_alone.len() < fandays::MAX_FANS) {
            days.data.left_alone.insert(id.to_string(), place);
        }
        (days.noted, days.worth) = (true, true);
    }

    /// Of the fans left alone (by id) those that sit where they sat then. Another one can have the id by now: the other
    /// one of two equal hubs, or one on a new board. Without a place it is known by its id alone, as before.
    pub fn still_meant(&self, mut quiet: BTreeMap<String, String>) -> BTreeMap<String, String> {
        let g = self.lock();
        quiet.retain(|id, _| g.days.data.left_alone.get(id).is_none_or(|at| g.days.places.get(id).is_some_and(|now| now.as_ref() == Some(at))));
        quiet
    }

    /// Called after every reading: only decides. A worker writes what is worth it, every twenty minutes at most.
    pub fn tick(self: &Arc<Self>, now_s: i64, skip: impl Fn() -> bool) {
        if !self.lock().days.worth {
            return;
        }
        {
            let mut p = self.pace.lock().unwrap_or_else(|e| e.into_inner());
            if p.is_none() {
                *p = Some(now_s);
            }
            if !worker::every(&mut p, now_s, WRITE_EVERY_S) {
                return;
            }
            if skip() {
                *p = Some(now_s - WRITE_EVERY_S);
                return;
            }
        }
        let Some(flight) = Flight::take(&self.flight) else { return };
        let me = self.clone();
        worker::spawn("fan-days", move || {
            let _flight = flight;
            me.flush();
        });
    }

    /// Writes what is remembered if anything was noted (also at quit). The copy is made under the lock, the write is not.
    pub fn flush(&self) {
        let (path, copy) = {
            let mut g = self.lock();
            let days = &mut g.days;
            let Some((path, _)) = days.file.as_ref().filter(|_| days.noted) else { return };
            let path = path.clone();
            days.data.tidy(days.today);
            (days.noted, days.worth) = (false, false);
            (path, days.data.clone())
        };
        if fandays::save(&path, &copy).is_err() {
            let mut g = self.lock();
            (g.days.noted, g.days.worth) = (true, true);
        }
    }

    /// Folds one reading in. Cheap: a few fans, a few hundred kept averages, no allocation beyond new names.
    pub fn update(&self, s: &Sample) {
        let t = s.t_ms.div_euclid(1000);
        let temps = temps_of(s);
        let cool = temps.hottest.as_ref().is_some_and(|(_, h)| *h < COOL_C);
        let mut g = self.lock();
        let g = &mut *g;
        // After a break (the computer slept, or the clock was set) what was before says nothing about now.
        if g.last_s.is_some_and(|l| broke(l, t)) {
            g.heat.clear();
            g.means.clear();
        }
        g.last_s = Some(t);
        g.days.today = crate::timeutil::day_of(t, &crate::timeutil::local_offset_s);
        let now = [temps.cpu, temps.gpu.as_ref().map(|(_, c)| *c)];
        let (mean, longer) = g.mean(t, now);
        let hot = mean.hottest() > HOT_C;
        let card = temps.gpu.as_ref().map(|(name, _)| (name.clone(), mean.gpu));
        g.hottest = [Some((PROCESSOR.to_string(), mean.cpu)), card, temps.others.clone()].into_iter().flatten().reduce(|a, b| if b.1 > a.1 { b } else { a });
        for fan in &s.fans {
            let turning = fan.rpm > 0;
            if !g.fans.contains_key(&fan.id) {
                // The readings leave a fan out until it turns: one that turns up later stood still until now.
                let still_since = (g.heat.len() > 1).then_some(t);
                g.fans.insert(fan.id.clone(), FanState { label: fan.label.clone(), read_s: t, still_since, ..Default::default() });
                if !fan.graphics {
                    g.days.arrived(&fan.id, &fan.label, t, turning);
                }
            }
            let Some(st) = g.fans.get_mut(&fan.id) else { continue };
            if !fan.graphics && (t < st.read_s || t - st.read_s > MAX_STEP_S) {
                g.days.arrived(&fan.id, &fan.label, t, turning);
            }
            // The same break for one fan: its chip or driver was away, which is not a fan that stopped.
            if broke(st.read_s, t) {
                st.all_well();
                (st.turning_since, st.still_since, st.odd, st.before_stop, st.loud_since) = (None, None, None, None, None);
                st.fell = false;
                (st.rest, st.warm, st.rest_warm) = (Heat::default(), 0, 0);
            }
            let step = (t - st.read_s).clamp(0, MAX_STEP_S);
            st.read_s = t;
            let (was_turning, was_still) = (st.turning_since, st.still_since);
            if !st.believe(turning, t) {
                continue;
            }
            let (since, first) = if turning { (st.turning_since, was_turning.is_none()) } else { (st.still_since, was_still.is_none()) };
            let since = since.unwrap_or(t);
            st.fell = !turning && (st.fell || was_turning.is_some());
            if !fan.graphics {
                g.days.note(&fan.id, &fan.label, Reading { t, day: g.days.today, step: if first { (t - since).min(MAX_STEP_S) } else { step }, turning, since });
            }
            if turning {
                if let Some(since) = was_still {
                    st.starts_at = st.starts_at.max(mean).max(Heat { cpu: now[0].unwrap_or(0.0), gpu: now[1].unwrap_or(0.0) });
                    // One that comes and goes all the time does not stand still.
                    if t - since < MEAN_S {
                        st.warm = 0;
                    }
                }
                if !st.seen_spinning {
                    (st.seen_spinning, st.first_s, st.last_s) = (true, t, t);
                }
                let step = (t - st.last_s).clamp(0, MAX_STEP_S);
                st.last_s = t;
                let key = fan.rpm / BUCKET_RPM;
                if step > 0 && (st.spent.contains_key(&key) || st.spent.len() < MAX_BUCKETS) {
                    *st.spent.entry(key).or_insert(0) += step;
                }
                st.max = st.max.max(fan.rpm);
                st.all_well();
                st.before_stop = None;
                if st.turning_since.is_some_and(|since| t - since >= MEAN_S) {
                    st.top = st.top.max(mean);
                    st.came_back();
                }
                let near_full = u64::from(fan.rpm) * 100 >= u64::from(st.max) * u64::from(NEAR_FULL_PCT);
                st.loud_since = if near_full && cool { st.loud_since.or(Some(t)) } else { None };
                continue;
            }
            st.loud_since = None;
            st.known = !fan.graphics && !st.seen_spinning && g.days.always(&fan.id);
            if fan.graphics || !st.seen() {
                st.all_well();
                continue;
            }
            // A fan on the board that is named for the graphics card goes by the card's heat, and only by that.
            let card = is_graphics(&st.label);
            let still_since = st.still_since.unwrap_or(t);
            let stood = t - still_since;
            let (limits, last, long) = if card { (Limits::default(), mean.gpu, longer.gpu) } else { (self.limits, mean.cpu, longer.cpu) };
            // Once said, it stays until the heat is gone: a card that comes and goes helps nobody.
            st.at_top = stood >= MEAN_S && last >= limits.top || st.at_top && last >= limits.high;
            st.very_hot = st.at_top || stood >= HIGH_FOR_S && long >= limits.high || st.very_hot && last > HOT_C;
            if let Some(since) = was_turning {
                let steady = st.last_s - since >= STEADY_S;
                st.before_stop = g.means.iter().map(|(_, h)| *h).reduce(Heat::max).filter(|_| steady).map(|h| Heat { cpu: h.cpu - SAME_C, gpu: h.gpu - SAME_C });
            }
            // An average from before it stopped is no heat it rests at.
            if stood >= MEAN_S {
                st.rest = st.rest.max(mean);
            }
            // A reading that did not come is no dip.
            let gone = |i: usize, usual: f32| now[i].is_none() && usual > 0.0;
            if now[1].into_iter().chain(now[0].filter(|_| !card)).any(|c| c > HOT_C) {
                st.warm_since = st.warm_since.or(Some(t));
            } else if !(gone(1, mean.gpu) || !card && gone(0, mean.cpu)) {
                st.warm_since = None;
            }
            st.warmed |= st.warm_since.is_some_and(|s| t - s >= STOPPED_FOR_S);
            // Where it has rested before and come back, it may be resting again.
            let heat = Heat { cpu: if card { 0.0 } else { mean.cpu }, gpu: mean.gpu };
            let step = if was_turning.is_some() { stood } else { step };
            if was_turning.is_some() {
                st.stopped_warm = heat.hottest() > HOT_C;
            }
            let too_long = st.rests_too_long(heat.hottest() > HOT_C, step);
            let news = heat.is_new(if too_long { Heat::default() } else { st.rested_twice });
            st.count_warm(news, step);
            if too_long && news {
                // The quarter of an hour is over already.
                st.count_warm(true, WARM_FOR_S);
            }
            if !hot {
                st.before_stop = None;
            }
            let own = pair(&st.label, &temps).filter(|f| f.kind == "processor");
            let own_hot = own.as_ref().is_some_and(|f| f.temp_c > HOT_C);
            let rests = !card && news && (st.before_stop.is_some_and(|b| mean.reaches(b)) || st.top.hottest() > HOT_C && mean.reaches(st.top.max(st.starts_at)));
            // Counted from the first of the two readings that showed it standing still.
            let from = if was_turning.is_some() { still_since } else { t };
            st.stopped_since = if own_hot { st.stopped_since.or(Some(from)) } else { st.stopped_since.filter(|_| gone(0, mean.cpu)) };
            st.rested_since = if rests { st.rested_since.or(Some(from)) } else { None };
            let named = is_processor(&st.label);
            st.part = match own {
                Some(f) if own_hot || st.very_hot => Some((f.name, f.temp_c, true)),
                // Said a moment ago, and just out of the warmth: it is still about the same part.
                _ if !(st.very_hot || rests || news) => st.part.take().filter(|_| st.long_rest),
                _ if !card && (st.very_hot || mean.cpu >= mean.gpu) => Some((PROCESSOR.into(), mean.cpu, named)),
                _ => temps.gpu.as_ref().map(|(name, _)| (name.clone(), mean.gpu, named)).or_else(|| st.part.take()),
            };
        }
        g.means.push_back((t, mean));
    }

    /// The name shown for a fan, if it was seen turning since Lunaris started or every day before. The chip's name goes
    /// with it when another fan has the same label.
    pub fn name_of(&self, id: &str) -> Option<String> {
        let g = self.lock();
        g.fans.get(id).is_some_and(FanState::seen).then(|| shown_name(&g.fans, id))
    }

    /// What has held for long enough, as of the last reading. Nothing when the readings stopped coming.
    pub fn fact(&self, now_s: i64) -> FanFact {
        let g = self.lock();
        let Some(last) = g.last_s else { return FanFact::default() };
        if now_s - last > STALE_S || last > now_s + STALE_S {
            return FanFact::default();
        }
        let mut out = FanFact::default();
        // A fan that is not in the last reading, or turned in it, is not one that reads 0.
        for (id, st) in g.fans.iter().filter(|(_, st)| st.read_s == last && st.odd.is_none()) {
            let long = |since: Option<i64>, secs: i64| since.is_some_and(|s| last - s >= secs);
            let (days, named) = (g.days.data.fans.get(id), is_processor(&st.label));
            let always = days.is_some_and(|f| f.always(g.days.today));
            let last_day = days.and_then(|f| f.last_day(g.days.today)).filter(|d| always && *d != g.days.today);
            let card = is_graphics(&st.label);
            if let Some((part, temp_c, named)) = &st.part {
                let sooner = st.very_hot || long(st.stopped_since, STOPPED_FOR_S) || st.warmed && long(st.rested_since, RESTED_FOR_S);
                if sooner || st.warmed && st.long_rest {
                    let again = if card { ("the graphics card", TOP_C) } else { (PROCESSOR, self.limits.top) };
                    out.stopped.push(StoppedFan { id: id.clone(), label: shown_name(&g.fans, id), part: part.clone(), temp_c: *temp_c, named: *named, very_hot: st.very_hot, at_top: st.at_top, long_rest: !sooner, again, hot: true, always, last_day });
                    continue;
                }
            }
            // Not in the heat, or not for long enough: what is left is whether it always turned.
            if st.still_since.is_some() && days.is_some_and(|f| f.stopped(last, g.days.today)) && !g.stopped_together(id, last) {
                let again = if card { ("the graphics card", TOP_C) } else if named { (PROCESSOR, HOT_C) } else { (PROCESSOR, self.limits.top) };
                let (part, temp_c) = g.hottest();
                out.stopped.push(StoppedFan { id: id.clone(), label: shown_name(&g.fans, id), part, temp_c, named, very_hot: false, at_top: false, long_rest: false, again, hot: false, always, last_day });
            }
            if long(st.loud_since, LOUD_FOR_S) && st.max_is_trusted(last) {
                out.loud.push(shown_name(&g.fans, id));
            }
        }
        // What is hot comes first, then the fan that cools the processor: the card names one.
        out.stopped.sort_by_key(|f| (!f.hot, !f.named, !f.very_hot, f.long_rest));
        out
    }
}

/// The readings from one to the next do not belong together: too long between them, or the clock went back.
fn broke(before: i64, now: i64) -> bool {
    now < before || now - before > STALE_S
}

fn shown_name(fans: &BTreeMap<String, FanState>, id: &str) -> String {
    let Some(st) = fans.get(id) else { return String::new() };
    if fans.values().filter(|o| o.seen() && o.label == st.label).count() < 2 {
        return st.label.clone();
    }
    format!("{} ({})", st.label, id.split(['/', crate::sample::hwmon::ONLY_NOW]).next().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::disks::Drive;
    use crate::sample::fanheat::Follows;
    use crate::sample::hwmon::Fan;
    use crate::sample::{CpuView, MemView, Rates, Rates2};

    fn fan(label: &str, rpm: u32) -> Fan {
        on("board", label, rpm)
    }

    fn on(chip: &str, label: &str, rpm: u32) -> Fan {
        Fan { id: format!("{chip}/{label}"), label: label.into(), graphics: chip == "amdgpu", rpm, max_rpm: rpm, follows: None::<Follows> }
    }

    fn sample(t_s: i64, cpu_c: f32, fans: Vec<Fan>) -> Sample {
        Sample {
            t_ms: t_s * 1000,
            cpu: CpuView { load_pct: 5.0, per_thread: vec![], temp_c: Some(cpu_c), freq_mhz: None, watts: None, model: String::new() },
            gpus: vec![],
            mem: MemView { total_kb: 1000, used_kb: 500, swap_total_kb: 0, swap_used_kb: 0, stick_temps_c: vec![], pressure: None, pressure_level: crate::sample::pressure::Level::None, swap_kind: crate::sample::swap::SwapKind::None },
            drives: Vec::<Drive>::new(),
            unmounted: vec![],
            io: Rates { read_bps: 0, write_bps: 0 },
            net: Rates2 { rx_bps: 0, tx_bps: 0 },
            batteries: vec![],
            locked: vec![],
            fans,
            volts: vec![],
            uptime_secs: 0,
        }
    }

    /// Feeds one reading every 5 s from `from` for `secs`.
    fn run(w: &FanWatch, from: i64, secs: i64, cpu_c: f32, fans: impl Fn(i64) -> Vec<Fan>) {
        let mut t = from;
        while t <= from + secs {
            w.update(&sample(t, cpu_c, fans(t)));
            t += 5;
        }
    }

    #[test]
    fn a_fan_that_was_turning_and_is_gone_while_its_part_is_hot_is_reported_after_a_minute() {
        let w = FanWatch::default();
        run(&w, 0, 100, 50.0, |_| vec![fan("CPU Fan", 1200), fan("Fan 2", 800)]);
        // The CPU fan reads 0 with the processor at 78.
        run(&w, 105, 50, 78.0, |_| vec![fan("CPU Fan", 0), fan("Fan 2", 800)]);
        assert_eq!(w.fact(155), FanFact::default(), "not yet a minute");
        run(&w, 160, 20, 78.0, |_| vec![fan("CPU Fan", 0), fan("Fan 2", 800)]);
        let f = w.fact(180);
        assert_eq!(f.stopped.len(), 1);
        assert_eq!((f.stopped[0].label.as_str(), f.stopped[0].part.as_str(), f.stopped[0].temp_c), ("CPU Fan", "the processor", 78.0));
        // It comes back: the card goes.
        w.update(&sample(185, 78.0, vec![fan("CPU Fan", 1100), fan("Fan 2", 800)]));
        assert!(w.fact(185).stopped.is_empty());
        // A pump is told just as quickly, also when it is the only one there.
        let w = FanWatch::default();
        run(&w, 0, 20, 50.0, |_| vec![fan("AIO Pump", 2400)]);
        run(&w, 25, 60, 74.0, |_| vec![fan("AIO Pump", 0)]);
        assert_eq!(w.fact(85).stopped.iter().map(|f| (f.label.as_str(), f.named)).collect::<Vec<_>>(), [("AIO Pump", true)]);
    }

    #[test]
    fn a_fan_never_seen_turning_is_never_accused() {
        let w = FanWatch::default();
        // "Fan 4" is an empty header: it never read anything but 0.
        run(&w, 0, 300, 90.0, |_| vec![fan("Fan 2", 800), fan("CPU Fan", 0), fan("Fan 4", 0)]);
        assert_eq!(w.fact(300), FanFact::default());
    }

    #[test]
    fn a_cool_part_means_a_fan_that_stops_on_purpose_is_left_alone() {
        let w = FanWatch::default();
        run(&w, 0, 20, 40.0, |_| vec![fan("GPU Fan", 900), fan("Fan 2", 800)]);
        run(&w, 25, 400, 60.0, |_| vec![fan("GPU Fan", 0), fan("Fan 2", 800)]);
        assert!(w.fact(425).stopped.is_empty());
    }

    /// Feeds one reading every 5 s from `from` for `secs`, with the heat as a function of the time.
    fn play(w: &FanWatch, from: i64, secs: i64, cpu_c: impl Fn(i64) -> f32, fans: impl Fn(i64) -> Vec<Fan>) -> Vec<(i64, FanFact)> {
        (0..=secs / 5).map(|i| from + i * 5).map(|t| {
            w.update(&sample(t, cpu_c(t), fans(t)));
            (t, w.fact(t))
        }).collect()
    }

    #[test]
    fn any_fan_that_stops_in_steady_heat_is_told_after_three_minutes() {
        let w = FanWatch::default();
        run(&w, 0, 600, 80.0, |_| vec![fan("Fan 2", 1400), fan("Fan 3", 900)]);
        let seen = play(&w, 605, 240, |_| 82.0, |_| vec![fan("Fan 2", 0), fan("Fan 3", 900)]);
        let first = seen.iter().find(|(_, f)| !f.stopped.is_empty()).unwrap();
        assert_eq!(first.0, 785);
        assert_eq!((first.1.stopped[0].label.as_str(), first.1.stopped[0].part.as_str(), first.1.stopped[0].named), ("Fan 2", "the processor", false));
        assert!((80.0..=82.0).contains(&first.1.stopped[0].temp_c));
    }

    #[test]
    fn a_fan_that_dies_while_cool_is_told_once_it_is_as_hot_as_when_it_last_ran() {
        let w = FanWatch::default();
        run(&w, 0, 600, 80.0, |_| vec![fan("Fan 2", 1400), fan("Fan 3", 900)]);
        run(&w, 605, 600, 50.0, |_| vec![fan("Fan 2", 700), fan("Fan 3", 900)]);
        run(&w, 1210, 600, 50.0, |_| vec![fan("Fan 2", 0), fan("Fan 3", 900)]);
        // Hot, but not as hot as it is known to run at: it may start later, so nothing is said yet.
        run(&w, 1815, 600, 75.0, |_| vec![fan("Fan 2", 0), fan("Fan 3", 900)]);
        assert!(w.fact(2415).stopped.is_empty());
        let seen = play(&w, 2420, 600, |_| 82.0, |_| vec![fan("Fan 2", 0), fan("Fan 3", 900)]);
        let first = seen.iter().find(|(_, f)| !f.stopped.is_empty()).unwrap();
        assert!((2420 + RESTED_FOR_S..2420 + RESTED_FOR_S + 60).contains(&first.0), "{}", first.0);
        assert!(!first.1.stopped[0].very_hot && !first.1.stopped[0].long_rest);
    }

    /// The same with a graphics card.
    fn with_card(t_s: i64, cpu_c: f32, gpu_c: f32, fans: Vec<Fan>) -> Sample {
        let mut s = sample(t_s, cpu_c, fans);
        s.gpus.push(crate::sample::gpu::Gpu { name: "Example Card".into(), kind: crate::sample::gpu::GpuKind::Discrete, load_pct: None, temp_c: Some(gpu_c), watts: None, clock_mhz: None, vram_used_mb: None, vram_total_mb: None, volts: None, power_limit_w: None, asleep: false, missing: None });
        s
    }

    /// From `a` to `b` in `secs` seconds, starting at `at`, and flat before and after.
    fn ramp(t: i64, at: i64, secs: i64, a: f32, b: f32) -> f32 {
        a + (b - a) * ((t - at) as f32 / secs as f32).clamp(0.0, 1.0)
    }

    /// One way for a processor's fan to die on a board that calls it "Fan 2": a processor, a graphics card and the
    /// speed of the fan over time (no speed: the computer sleeps). `from` is the moment the seconds are counted from.
    struct Death {
        what: &'static str,
        from: i64,
        /// After how many seconds the rule before this one spoke: any fan at 0 for a minute, with any part over 70.
        before: i64,
        at: fn(i64) -> Option<(f32, f32, u32)>,
    }

    const DEATHS: [Death; 8] = [
        Death { what: "in a game, and the card falls from 65 to 58", from: 900, before: 60, at: |t| Some((ramp(t, 900, 60, 72.0, 95.0), ramp(t, 900, 60, 65.0, 58.0), if t < 900 { 1400 } else { 0 })) },
        Death { what: "in a game that keeps the processor at 88", from: 900, before: 60, at: |t| Some((ramp(t, 900, 60, 74.0, 88.0), ramp(t, 900, 60, 65.0, 58.0), if t < 900 { 1400 } else { 0 })) },
        Death { what: "in a long compile after a game", from: 1020, before: 60, at: |t| Some((if t < 900 { 76.0 } else { ramp(t, 1020, 60, 82.0, 95.0) }, ramp(t, 900, 300, 70.0, 42.0), if t < 1020 { 1400 } else { 0 })) },
        Death { what: "at idle, five minutes before a game", from: 1500, before: 410, at: |t| Some((ramp(t, 1800, 100, if t < 900 { 76.0 } else { 45.0 }, 95.0), if t < 900 { 70.0 } else { ramp(t, 1800, 300, 40.0, 60.0) }, if t < 1500 { 700 } else { 0 })) },
        Death { what: "while the computer sleeps", from: 4500, before: 210, at: |t| match t {
            t if t < 900 => Some((76.0, 70.0, 1400)),
            t if t < 4500 => None,
            t => Some((ramp(t, 4600, 100, 45.0, 95.0), ramp(t, 4600, 300, 40.0, 60.0), 0)),
        } },
        Death { what: "after it was seen turning below 60 only", from: 900, before: 105, at: |t| Some((ramp(t, 900, 120, 55.0, 95.0), ramp(t, 900, 300, 45.0, 62.0), if t < 900 { 700 } else { 0 })) },
        Death { what: "the same, and the processor stays at 87", from: 900, before: 115, at: |t| Some((ramp(t, 900, 120, 55.0, 87.0), ramp(t, 900, 300, 45.0, 62.0), if t < 900 { 700 } else { 0 })) },
        Death { what: "with a processor that jumps up and down by 6", from: 900, before: 70, at: |t| Some((ramp(t, 900, 60, 72.0, 90.0) + if t % 10 == 0 { 6.0 } else { -6.0 }, 55.0, if t < 900 { 1400 } else { 0 })) },
    ];

    #[test]
    fn a_dead_processor_fan_without_a_name_is_told_whatever_the_graphics_card_does() {
        // With the window open a reading comes every second, else every five.
        for (d, pace) in DEATHS.iter().flat_map(|d| [(d, 1), (d, 5)]) {
            let w = FanWatch::default();
            let told = (0..=(d.from + 1800) / pace).map(|i| i * pace).find(|t| {
                let Some((cpu, gpu, rpm)) = (d.at)(*t) else { return false };
                w.update(&with_card(*t, cpu, gpu, vec![fan("Fan 2", rpm), fan("Fan 3", 900), fan("Fan 5", 0)]));
                let stopped = w.fact(*t).stopped;
                assert!(stopped.iter().all(|f| f.label == "Fan 2") && (stopped.is_empty() || *t >= d.from), "{}: {stopped:?} at {t}", d.what);
                !stopped.is_empty()
            });
            let after = told.unwrap_or_else(|| panic!("{}: never told", d.what)) - d.from;
            assert!(after <= d.before + 180, "{}: {after} s, before {} s", d.what, d.before);
        }
    }

    /// A fan that dies at `from`: the processor, the card and whether it turns, over time (`None`: the computer sleeps).
    type Course = Box<dyn Fn(i64) -> Option<(Option<f32>, Option<f32>, bool)>>;
    /// What it is, the processor's critical heat, `from`, and the course of it.
    type Row = (String, Option<f32>, i64, Course);

    fn rows() -> Vec<Row> {
        let mut v: Vec<Row> = Vec::new();
        let mut add = |what: String, crit: Option<f32>, from: i64, at: Course| v.push((what, crit, from, at));
        // The card is a few degrees cooler than before in all of these.
        let card = |t: i64| Some(ramp(t, 900, 60, 65.0, 58.0));
        for x in [74.0, 78.0, 80.0, 82.0, 84.0, 84.9] {
            add(format!("settles at {x}"), None, 900, Box::new(move |t| Some((Some(ramp(t, 900, 60, 76.0, x)), card(t), t < 900))));
        }
        for (middle, by, every) in [(85.0, 6.0, 60), (85.0, 6.0, 240), (85.0, 6.0, 900), (92.0, 3.0, 120), (80.0, 12.0, 120)] {
            add(format!("swings by {by} around {middle} every {every} s"), None, 900, Box::new(move |t| Some((Some(middle + by * (t as f32 / every as f32 * std::f32::consts::TAU).sin()), card(t), t < 900))));
        }
        for (crit, x) in [None, Some(100.0)].into_iter().flat_map(|c| [85.0, 80.0, 75.0].map(|x| (c, x))) {
            add(format!("held at {x}, critical {crit:?}"), crit, 900, Box::new(move |t| Some((Some(x), card(t), t < 900))));
        }
        for cpu in [None, Some(72.0), Some(40.0)] {
            add(format!("the processor's sensor gives {cpu:?}, the card falls from 75 to 72"), None, 900, Box::new(move |t| Some((cpu, Some(ramp(t, 900, 60, 75.0, 72.0)), t < 900))));
        }
        for x in [88.0, 78.0] {
            add(format!("dies at {x}, sleeps ten minutes, wakes"), None, 1530, Box::new(move |t| (!(930..1530).contains(&t)).then(|| (Some(if t < 930 { x } else { ramp(t, 1530, 100, 45.0, x) }), Some(55.0), t < 900))));
        }
        add("dies from 75 to 80, turns again, dies again".into(), None, 2400, Box::new(|t| {
            let still = (900..1800).contains(&t) || t >= 2400;
            Some((Some(if still { ramp(t, if t < 2400 { 900 } else { 2400 }, 60, 75.0, 80.0) } else { 75.0 }), Some(55.0), !still))
        }));
        add("a game, dies at the desktop, the same game and a cooler card".into(), None, 2400, Box::new(|t| Some((Some(if t < 1200 { 78.0 } else { ramp(t, 2400, 60, 45.0, 78.0) }), Some(if t < 1200 { 66.0 } else { ramp(t, 2400, 200, 40.0, 62.0) }), t < 1800))));
        add("a reading is missing every 90 s, at 78".into(), None, 900, Box::new(move |t| Some(((t % 90 != 0).then_some(78.0), card(t), t < 900))));
        add("a loose plug: ten seconds of turning every five minutes".into(), None, 900, Box::new(move |t| Some((Some(78.0), card(t), t < 900 || (t - 900) % 300 >= 290))));
        v
    }

    /// The rule before all this, for any fan without a name: at 0 for a minute, with a part above 70 in every reading.
    #[derive(Default)]
    struct Minute(Option<i64>);

    impl Minute {
        fn told(&mut self, t: i64, hottest: f32, turning: bool) -> bool {
            self.0 = if turning || hottest <= HOT_C { None } else { self.0.or(Some(t)) };
            self.0.is_some_and(|s| t - s >= STOPPED_FOR_S)
        }
    }

    fn reading(t: i64, cpu: Option<f32>, gpu: Option<f32>, fans: Vec<Fan>) -> Sample {
        let mut s = with_card(t, 0.0, 0.0, fans);
        (s.cpu.temp_c, s.gpus[0].temp_c) = (cpu, gpu);
        s
    }

    #[test]
    fn a_dead_fan_without_a_name_is_told_in_every_heat() {
        for ((what, crit, from, at), pace) in rows().iter().flat_map(|r| [(r, 1), (r, 5)]) {
            let w = FanWatch::new(*crit);
            let told = (0..=(from + 3600) / pace).map(|i| i * pace).find(|t| {
                let Some((cpu, gpu, turning)) = at(*t) else { return false };
                w.update(&reading(*t, cpu, gpu, vec![fan("Fan 2", if turning { 1400 } else { 0 }), fan("Fan 3", 900)]));
                *t >= *from && !w.fact(*t).stopped.is_empty()
            });
            let after = told.unwrap_or_else(|| panic!("{what}: never told")) - from;
            // Three minutes in a heat that is dangerous, else a quarter of an hour and the time it takes to get warm.
            let limit = if what.contains("8.0, sleeps") { 400 } else if ["held at 85", "around 85", "around 92"].iter().any(|h| what.contains(h)) { 185 } else { WARM_FOR_S + 100 };
            assert!(after <= limit, "{what}: {after} s");
        }
        // Every fan of the board at once.
        for heat in [95.0, 80.0] {
            let w = FanWatch::default();
            run(&w, 0, 900, heat, |_| vec![fan("Fan 1", 900), fan("Fan 2", 1400)]);
            run(&w, 905, 200, heat, |_| vec![fan("Fan 1", 0), fan("Fan 2", 0)]);
            assert_eq!(w.fact(1105).stopped.len(), 2, "{heat}");
        }
    }

    #[test]
    fn a_heat_is_one_a_fan_rests_at_only_after_it_came_back_from_it_twice() {
        // Rests for five minutes at 78 and turns for ten at 76, some times over, then stands still at 78 for good.
        let after = |times: i64, turns: i64| {
            let w = FanWatch::default();
            run(&w, 0, 600, 76.0, |_| vec![fan("Fan 2", 1400), fan("Fan 3", 900)]);
            let mut t = 605;
            for _ in 0..times {
                run(&w, t, 295, 78.0, |_| vec![fan("Fan 2", 0), fan("Fan 3", 900)]);
                run(&w, t + 300, turns - 5, 76.0, |_| vec![fan("Fan 2", 1400), fan("Fan 3", 900)]);
                t += 300 + turns;
            }
            play(&w, t, 3600, |_| 78.0, |_| vec![fan("Fan 2", 0), fan("Fan 3", 900)]).iter().find(|(_, f)| !f.stopped.is_empty()).map(|(at, _)| at - t)
        };
        assert_eq!((after(0, 600), after(1, 600)), (Some(180), Some(180)));
        // An hour is no rest for a fan that never took more than five minutes.
        assert!(after(2, 600).is_some_and(|s| (WARM_FOR_S..WARM_FOR_S + 60).contains(&s)), "{:?}", after(2, 600));
        // A loose plug that lets it turn for some seconds is no quiet mode, however often.
        assert!(after(5, 20).is_some_and(|s| s <= WARM_FOR_S));
        // Known to rest at 78 is not known to rest at 84.
        let w = FanWatch::default();
        for i in 0..3 {
            run(&w, i * 900, 295, 78.0, |_| vec![fan("Fan 2", if i == 0 { 900 } else { 0 }), fan("Fan 3", 900)]);
            run(&w, i * 900 + 300, 595, 76.0, |_| vec![fan("Fan 2", 1400), fan("Fan 3", 900)]);
        }
        let seen = play(&w, 2700, 1200, |_| 84.0, |_| vec![fan("Fan 2", 0), fan("Fan 3", 900)]);
        assert!(seen.iter().any(|(_, f)| !f.stopped.is_empty()));
    }

    #[test]
    fn a_worn_fan_that_sticks_some_times_and_then_dies_is_told_and_a_long_rest_that_was_seen_is_not() {
        let after = |stuck: i64, times: i64, secs: i64| {
            let w = FanWatch::default();
            run(&w, 0, 600, 78.0, |_| vec![fan("Fan 2", 1400), fan("Fan 3", 900)]);
            let mut t = 605;
            for _ in 0..times {
                run(&w, t, stuck - 5, 78.0, |_| vec![fan("Fan 2", 0), fan("Fan 3", 900)]);
                run(&w, t + stuck, 595, 78.0, |_| vec![fan("Fan 2", 1400), fan("Fan 3", 900)]);
                t += stuck + 600;
            }
            play(&w, t, secs, |_| 78.0, |_| vec![fan("Fan 2", 0), fan("Fan 3", 900)]).iter().find(|(_, f)| !f.stopped.is_empty()).map(|(at, _)| at - t)
        };
        for times in [2, 4, 9] {
            assert!(after(120, times, 3600).is_some_and(|s| s <= WARM_FOR_S + 60), "{times}: {:?}", after(120, times, 3600));
        }
        // Twenty minutes at a time by design: an hour is the end of it.
        assert_eq!(after(1200, 3, 3000), None);
        assert!(after(1200, 3, 4200).is_some());
    }

    #[test]
    fn a_quarter_of_an_hour_in_the_warmth_is_told_as_that_and_goes_when_it_cools() {
        let w = FanWatch::default();
        run(&w, 0, 600, 60.0, |_| vec![fan("Fan 2", 900), fan("Fan 3", 900)]);
        let still = |_: i64| vec![fan("Fan 2", 0), fan("Fan 3", 900)];
        let seen = play(&w, 605, 1200, |_| 76.0, still);
        let (at, first) = seen.iter().find(|(_, f)| !f.stopped.is_empty()).unwrap();
        assert!((900..=960).contains(&(at - 605)), "{at}");
        assert_eq!((first.stopped[0].long_rest, first.stopped[0].part.as_str(), first.stopped[0].named, first.stopped[0].again), (true, "the processor", false, ("the processor", 92.0)));
        // A few cooler minutes do not take it away, an idle desktop does.
        run(&w, 1810, 120, 60.0, still);
        assert_eq!(w.fact(1930).stopped.len(), 1);
        run(&w, 1935, 420, 50.0, still);
        assert!(w.fact(2355).stopped.is_empty());
        // Short bursts beside an idle desktop never add up to it.
        let w = FanWatch::default();
        run(&w, 0, 600, 60.0, |_| vec![fan("Fan 2", 900), fan("Fan 3", 900)]);
        assert!(play(&w, 605, 14_400, |t| if t % 1200 < 180 { 78.0 } else { 45.0 }, still).iter().all(|(_, f)| f.stopped.is_empty()));
        // The processor's own fan, when its sensor went away and the card is warm.
        let w = FanWatch::new(Some(95.0));
        (0..=400).for_each(|i| w.update(&reading(i * 5, None, Some(76.0), vec![fan("CPU Fan", if i < 120 { 900 } else { 0 })])));
        let f = w.fact(2000).stopped;
        assert_eq!((f[0].named, f[0].part.as_str(), f[0].again), (true, "Example Card", ("the processor", 87.0)));
    }

    #[test]
    fn a_reading_that_did_not_come_is_not_a_cold_one() {
        // One in 18 is missing: the time to the card stays what it was.
        let told = |gaps: bool| {
            let w = FanWatch::default();
            (0..=400).map(|i| i * 5).find(|t| {
                w.update(&reading(*t, (!gaps || t % 90 != 0).then_some(90.0), Some(55.0), vec![fan("Fan 2", if *t < 900 { 900 } else { 0 })]));
                !w.fact(*t).stopped.is_empty()
            })
        };
        assert_eq!((told(false), told(true)), (Some(1080), Some(1080)));
        // The same for a fan named for the processor, and a card about the graphics card stays through such a moment.
        let w = FanWatch::default();
        (0..=40).for_each(|i| w.update(&reading(i * 5, (i % 9 != 0).then_some(78.0), Some(55.0), vec![fan("CPU Fan", if i < 20 { 900 } else { 0 })])));
        assert_eq!(w.fact(200).stopped.len(), 1);
        let w = FanWatch::default();
        (0..=400).for_each(|i| w.update(&reading(i * 5, None, (i != 400).then_some(76.0), vec![fan("Fan 2", if i < 120 { 900 } else { 0 })])));
        assert_eq!(w.fact(2000).stopped.len(), 1);
        // One lone reading after many missing ones says nothing about the minute.
        let w = FanWatch::default();
        (0..=300).for_each(|i| w.update(&reading(i * 5, (i < 180 || i == 299).then_some(if i < 180 { 60.0 } else { 99.0 }), Some(55.0), vec![fan("Fan 2", if i < 180 { 900 } else { 0 })])));
        assert!(w.fact(1500).stopped.is_empty());
    }

    #[test]
    fn a_quiet_mode_brings_no_more_cards_than_the_old_minute_did() {
        // Changing work over three hours, a fan that starts and stops at two heats of the processor itself or of a
        // sensor that follows it slowly, and a processor that is steady or jumps about.
        let (mut before, mut after) = (0, 0);
        for (on, off) in [(60.0, 50.0), (65.0, 55.0), (70.0, 60.0), (74.0, 71.5), (75.0, 65.0), (75.0, 70.0), (78.0, 74.0), (80.0, 60.0), (80.0, 75.0), (82.0, 78.0)] {
            for (slow, jumps) in [(5.0, 0.0), (5.0, 4.0), (300.0, 0.0), (300.0, 4.0)] {
                let mut cards = (0, 0);
                for seed in 1..=3u64 {
                    let (w, mut old) = (FanWatch::default(), Minute::default());
                    let mut dice = seed;
                    let mut roll = |a: f32, b: f32| {
                        dice = dice.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                        a + (b - a) * ((dice >> 40) as f32 / (1u64 << 24) as f32)
                    };
                    let (mut heat, mut sensor, mut goal, mut pace, mut until, mut on_now, mut seen, mut was) = (45.0f32, 45.0f32, 45.0f32, 60.0f32, 0, false, false, (-100, -100));
                    for t in (0..10_800).step_by(5) {
                        if t >= until {
                            (until, goal, pace) = (t + roll(120.0, 2400.0) as i64, roll(42.0, 90.0), roll(20.0, 480.0));
                        }
                        heat += (goal - if on_now { 6.0 } else { 0.0 } - heat) * 5.0 / pace;
                        let read = heat + roll(-jumps, jumps);
                        sensor += (read - sensor) * 5.0 / slow;
                        on_now = if on_now { sensor > off } else { sensor >= on };
                        seen |= on_now;
                        let mut fans = vec![fan("Fan 2", 900), fan("Fan 3", if on_now { 1100 } else { 0 })];
                        fans.truncate(if seen { 2 } else { 1 });
                        w.update(&with_card(t, read, 55.0, fans));
                        // Gone for a minute and back is a new card.
                        if seen && old.told(t, read, on_now) {
                            cards.0 += i32::from(t - was.0 > 60);
                            was.0 = t;
                        }
                        if !w.fact(t).stopped.is_empty() {
                            cards.1 += i32::from(t - was.1 > 60);
                            was.1 = t;
                        }
                    }
                }
                assert!(cards.1 <= cards.0, "{on}/{off}, sensor {slow} s, jumps {jumps}: {cards:?}");
                (before, after) = (before + cards.0, after + cards.1);
            }
        }
        assert!(before > 100 && after * 2 < before, "{before} before, {after} now");
    }

    #[test]
    fn a_processor_that_calls_itself_too_hot_earlier_is_believed() {
        let told = |crit: Option<f32>, cpu: f32| {
            let w = FanWatch::new(crit);
            run(&w, 0, 900, 55.0, |_| vec![fan("Fan 2", 700), fan("Fan 3", 900)]);
            play(&w, 905, 600, |_| cpu, |_| vec![fan("Fan 2", 0), fan("Fan 3", 900)]).iter().find(|(_, f)| !f.stopped.is_empty()).map(|(t, _)| t - 905)
        };
        assert_eq!((told(None, 80.0), told(Some(100.0), 80.0), told(Some(90.0), 80.0)), (None, None, Some(180)));
        assert_eq!((told(None, 93.0), told(Some(90.0), 83.0)), (Some(60), Some(60)));
        // A critical heat above the usual one changes nothing, and neither does one that cannot be meant.
        assert_eq!((told(Some(115.0), 93.0), told(Some(0.0), 80.0), told(Some(-1.0), 80.0)), (Some(60), None, None));
    }

    #[test]
    fn a_board_fan_named_for_the_graphics_card_is_told_when_the_card_is_very_hot_and_only_then() {
        let told = |chip: &'static str, gpu: f32| {
            let w = FanWatch::default();
            (0..=400).map(|i| i * 5).find_map(|t| {
                w.update(&with_card(t, 95.0, if t < 900 { 60.0 } else { gpu }, vec![on(chip, "GPU Fan", if t < 900 { 900 } else { 0 })]));
                w.fact(t).stopped.first().map(|f| (t - 900, f.part.clone(), f.temp_c))
            })
        };
        assert_eq!(told("board", 93.0), Some((60, "Example Card".to_string(), 93.0)));
        assert_eq!(told("board", 87.0).unwrap().0, 180);
        // Less hot: after a quarter of an hour. The card's own fan never.
        assert!((900..=960).contains(&told("board", 80.0).unwrap().0));
        assert_eq!((told("board", 68.0), told("amdgpu", 93.0)), (None, None));
    }

    #[test]
    fn one_reading_alone_changes_nothing() {
        // A running fan reads 0 once, a minute before it dies for good in steady heat.
        let w = FanWatch::default();
        run(&w, 0, 800, 80.0, |t| vec![fan("Fan 2", if t == 740 { 0 } else { 1400 }), fan("Fan 3", 900)]);
        run(&w, 805, 180, 80.0, |_| vec![fan("Fan 2", 0), fan("Fan 3", 900)]);
        assert_eq!(w.fact(985).stopped.len(), 1);
        // One reading of a dead fan that is not 0: at that moment nothing is said, and the time goes on.
        w.update(&sample(990, 80.0, vec![fan("Fan 2", 300), fan("Fan 3", 900)]));
        assert!(w.fact(990).stopped.is_empty());
        w.update(&sample(995, 80.0, vec![fan("Fan 2", 0), fan("Fan 3", 900)]));
        assert_eq!(w.fact(995).stopped.len(), 1);
        // One such reading does not make a fan of an empty header, and one missing reading does not end anything.
        let w = FanWatch::default();
        run(&w, 0, 1800, 95.0, |t| if t == 905 { vec![fan("Fan 3", 900)] } else { vec![fan("Fan 5", if t == 300 { 200 } else { 0 }), fan("Fan 3", 900)] });
        assert!(w.fact(1800).stopped.is_empty());
        let w = FanWatch::default();
        run(&w, 0, 600, 55.0, |_| vec![fan("Fan 2", 900), fan("Fan 3", 900)]);
        run(&w, 605, 60, 95.0, |t| if t == 640 { vec![fan("Fan 3", 900)] } else { vec![fan("Fan 2", 0), fan("Fan 3", 900)] });
        assert_eq!(w.fact(665).stopped.len(), 1);
    }

    #[test]
    fn a_fan_that_may_stand_still_is_told_again_only_at_the_top() {
        let quiet = BTreeMap::from([("board/Fan 2".to_string(), "Fan 2".to_string())]);
        let w = FanWatch::default();
        run(&w, 0, 600, 60.0, |_| vec![fan("Fan 2", 900), fan("Fan 3", 900)]);
        let still = |_: i64| vec![fan("Fan 2", 0), fan("Fan 3", 900)];
        run(&w, 605, 400, 88.0, still);
        let f = w.fact(1005);
        assert_eq!((f.stopped.len(), f.without(&quiet).stopped.len()), (1, 0));
        run(&w, 1010, 120, 95.0, still);
        assert_eq!(w.fact(1130).without(&quiet).stopped.len(), 1);
        // Down again, and gone.
        run(&w, 1135, 120, 75.0, still);
        assert!(w.fact(1255).without(&quiet).stopped.is_empty());
    }

    #[test]
    fn an_hour_of_quiet_mode_says_nothing() {
        // A board that starts its case fans at 80 degrees and lets them stand still again under 60, with games and
        // pauses, for an hour, and a jumpy processor (five degrees up and down from one reading to the next).
        let cpu = |t: i64| {
            let base = match t % 1200 {
                x if x < 300 => 45.0 + x as f32 * 0.14,
                x if x < 700 => 87.0,
                x if x < 900 => 87.0 - (x - 700) as f32 * 0.2,
                _ => 47.0,
            };
            base + if t % 10 == 0 { 5.0 } else { -5.0 }
        };
        let w = FanWatch::default();
        let mut on = false;
        let mut stops = 0;
        for i in 0..=720 {
            let t = i * 5;
            let c = cpu(t);
            let was = on;
            on = if on { c > 60.0 } else { c > 80.0 };
            stops += usize::from(was && !on);
            w.update(&sample(t, c, vec![fan("Fan 2", 900), fan("Fan 3", if on { 1100 } else { 0 })]));
            assert_eq!(w.fact(t).stopped, vec![], "at {t}, {c} degrees");
        }
        assert!(stops >= 3, "{stops}");
        // The same hour at 72 degrees throughout: warm, still, and under the heat it starts at.
        for i in 1..=720 {
            let t = 3600 + i * 5;
            w.update(&sample(t, 72.0, vec![fan("Fan 2", 900), fan("Fan 3", 0)]));
            assert_eq!(w.fact(t).stopped, vec![], "at {t}");
        }
        // A fan that follows the graphics card: it turned in a game and stands still through an hour's compile. That
        // looks like a dead one, so after a quarter of an hour it is said, as no more than that.
        let w = FanWatch::default();
        for i in 0..=900 {
            let (t, game) = (i * 5, i < 180);
            w.update(&with_card(t, if game { 78.0 } else { 82.0 }, if game { 70.0 } else { 42.0 }, vec![fan("Fan 2", 900), fan("Fan 3", if game { 1100 } else { 0 })]));
            let f = w.fact(t).stopped;
            assert!(f.iter().all(|f| f.long_rest) && f.len() == usize::from(t >= 900 + WARM_FOR_S), "at {t}: {f:?}");
        }
    }

    /// Two hours of a fan that starts at `on` and stops at `off`: the heat goes up while it stands and down while it
    /// turns, `slow` seconds long. How often a card came up is given back.
    fn quiet_mode(on: f32, off: f32, slow: f32) -> usize {
        let w = FanWatch::default();
        let (mut c, mut turning, mut seen, mut told, mut cards) = (45.0f32, false, false, false, 0);
        for i in 0..1440 {
            let t = i * 5;
            c += (if turning { off - 0.3 } else { on + 0.5 } - c) * 5.0 / slow;
            turning = if turning { c > off } else { c >= on };
            // The readings leave a fan out until it has turned once.
            seen |= turning;
            let mut fans = vec![fan("Fan 2", 900), fan("Fan 3", if turning { 1100 } else { 0 })];
            fans.truncate(if seen { 2 } else { 1 });
            w.update(&with_card(t, c, 55.0, fans));
            let now = !w.fact(t).stopped.is_empty();
            cards += usize::from(now && !told);
            told = now;
        }
        cards
    }

    #[test]
    fn a_quiet_mode_that_starts_and_stops_close_together_is_learned() {
        let cards = |on, off| [60.0, 120.0, 240.0, 480.0].map(|slow| quiet_mode(on, off, slow));
        // A slow one cannot be told from a dead fan at first. After it came back twice: quiet for the rest of the two hours.
        assert_eq!((cards(80.0, 60.0), cards(74.0, 71.5)), ([0, 0, 0, 1], [0, 0, 2, 2]));
        assert!(cards(75.0, 70.0).into_iter().chain(cards(82.0, 78.0)).all(|n| n <= 2));
        // It still dies like any other: at a heat it never rested at.
        let w = FanWatch::default();
        run(&w, 0, 60, 74.0, |_| vec![fan("Fan 2", 900), fan("Fan 3", 0)]);
        run(&w, 65, 600, 72.0, |_| vec![fan("Fan 2", 900), fan("Fan 3", 1100)]);
        run(&w, 670, 60, 71.0, |_| vec![fan("Fan 2", 900), fan("Fan 3", 0)]);
        run(&w, 735, 600, 78.0, |_| vec![fan("Fan 2", 900), fan("Fan 3", 1100)]);
        run(&w, 1340, 200, 78.0, |_| vec![fan("Fan 2", 900), fan("Fan 3", 0)]);
        assert_eq!(w.fact(1540).stopped.len(), 1);
    }

    #[test]
    fn graphics_card_fans_are_never_reported_as_stopped() {
        let w = FanWatch::default();
        run(&w, 0, 900, 85.0, |_| vec![on("amdgpu", "Fan 1", 1500), fan("GPU Fan", 1500), fan("Fan 1", 900)]);
        run(&w, 905, 900, 85.0, |_| vec![on("amdgpu", "Fan 1", 0), fan("GPU Fan", 0), fan("Fan 1", 900)]);
        assert!(w.fact(1805).stopped.is_empty());
    }

    #[test]
    fn two_chips_with_a_fan_1_are_two_fans() {
        let w = FanWatch::default();
        run(&w, 0, 600, 80.0, |_| vec![fan("Fan 1", 1400), on("examplehub", "Fan 1", 900)]);
        run(&w, 605, 200, 80.0, |_| vec![fan("Fan 1", 1400), on("examplehub", "Fan 1", 0)]);
        let f = w.fact(805);
        assert_eq!(f.stopped.iter().map(|x| (x.id.as_str(), x.label.as_str())).collect::<Vec<_>>(), [("examplehub/Fan 1", "Fan 1 (examplehub)")]);
        assert_eq!((w.name_of("board/Fan 1").as_deref(), w.name_of("board/Fan 9")), (Some("Fan 1 (board)"), None));
    }

    #[test]
    fn a_fan_that_leaves_the_readings_did_not_stop() {
        // Its hub was unplugged, or its driver was taken out; the other fans still report.
        let w = FanWatch::default();
        run(&w, 0, 600, 80.0, |_| vec![fan("CPU Fan", 1400), on("examplehub", "Fan 1", 900)]);
        run(&w, 605, 600, 85.0, |_| vec![on("examplehub", "Fan 1", 900)]);
        assert!(w.fact(1205).stopped.is_empty());
    }

    #[test]
    fn a_pause_in_the_readings_starts_the_minute_again() {
        let w = FanWatch::default();
        run(&w, 0, 600, 80.0, |_| vec![fan("CPU Fan", 1400)]);
        run(&w, 605, 40, 80.0, |_| vec![fan("CPU Fan", 0)]);
        // The computer slept for an hour; on waking the fans start up a little later than the readings.
        run(&w, 4245, 30, 80.0, |_| vec![fan("CPU Fan", 0)]);
        assert!(w.fact(4275).stopped.is_empty());
        run(&w, 4280, 60, 80.0, |_| vec![fan("CPU Fan", 0)]);
        assert_eq!(w.fact(4340).stopped.len(), 1);
    }

    #[test]
    fn the_part_cooling_down_again_resets_the_minute() {
        let w = FanWatch::default();
        run(&w, 0, 20, 40.0, |_| vec![fan("CPU Fan", 900), fan("Fan 2", 800)]);
        run(&w, 25, 40, 80.0, |_| vec![fan("CPU Fan", 0), fan("Fan 2", 800)]);
        run(&w, 70, 10, 50.0, |_| vec![fan("CPU Fan", 0), fan("Fan 2", 800)]);
        run(&w, 85, 40, 80.0, |_| vec![fan("CPU Fan", 0), fan("Fan 2", 800)]);
        assert!(w.fact(125).stopped.is_empty(), "40 s since it got hot again");
    }

    #[test]
    fn no_fans_at_all_means_the_driver_went_not_that_every_fan_stopped() {
        let w = FanWatch::default();
        run(&w, 0, 20, 50.0, |_| vec![fan("CPU Fan", 900)]);
        run(&w, 25, 300, 90.0, |_| vec![]);
        assert_eq!(w.fact(325), FanFact::default());
    }

    #[test]
    fn a_fan_at_its_top_speed_for_ten_minutes_while_cool_is_loud_but_a_steady_fan_is_not() {
        let w = FanWatch::default();
        // Varied fan: slow for a while, then near its top for 11 minutes, everything at 45 degrees.
        run(&w, 0, 100, 45.0, |_| vec![fan("Fan 2", 600), fan("Pump", 2800)]);
        run(&w, 105, 660, 45.0, |_| vec![fan("Fan 2", 1500), fan("Pump", 2800)]);
        let f = w.fact(765);
        assert_eq!(f.loud, vec!["Fan 2".to_string()], "the pump never varied, so it has no 'full speed'");
    }

    #[test]
    fn a_boot_time_ramp_up_followed_by_a_steady_speed_is_never_full_speed() {
        let w = FanWatch::default();
        // Autostart at login: the fan is read at 300 rpm once, then holds a steady 1200 for an hour, cool.
        w.update(&sample(0, 40.0, vec![fan("Fan 2", 300)]));
        run(&w, 5, 3600, 40.0, |_| vec![fan("Fan 2", 1200)]);
        assert!(w.fact(3605).loud.is_empty());
        // Even a ramp of half a minute is not a spell of running slower.
        let w = FanWatch::default();
        run(&w, 0, 30, 40.0, |_| vec![fan("Fan 2", 500)]);
        run(&w, 35, 3000, 40.0, |_| vec![fan("Fan 2", 1200)]);
        assert!(w.fact(3035).loud.is_empty(), "about 30 s slow is under the minute");
    }

    #[test]
    fn a_minute_of_running_slower_counts_even_when_it_came_in_pieces() {
        let pieces = |slow_each: i64| {
            let w = FanWatch::default();
            run(&w, 0, slow_each, 40.0, |_| vec![fan("Fan 2", 600)]);
            run(&w, slow_each + 5, 100, 40.0, |_| vec![fan("Fan 2", 1500)]);
            run(&w, slow_each + 110, slow_each, 40.0, |_| vec![fan("Fan 2", 600)]);
            let from = 2 * slow_each + 115;
            run(&w, from, 700, 40.0, |_| vec![fan("Fan 2", 1500)]);
            w.fact(from + 700).loud.len()
        };
        assert_eq!(pieces(35), 1, "two stretches of about 35 s make over a minute");
        assert_eq!(pieces(25), 0, "two stretches of about 25 s do not");
    }

    #[test]
    fn the_top_speed_is_not_trusted_before_ten_minutes_of_watching() {
        let w = FanWatch::default();
        run(&w, 0, 100, 40.0, |_| vec![fan("Fan 2", 600)]);
        run(&w, 105, 450, 40.0, |_| vec![fan("Fan 2", 1500)]);
        assert!(w.fact(555).loud.is_empty());
        // The state stays small however the speed wanders.
        let w = FanWatch::default();
        for t in 0..2000 {
            w.update(&sample(t * 5, 40.0, vec![fan("Fan 2", 100 + (t as u32 * 37) % 9000)]));
        }
        assert!(w.inner.lock().unwrap().fans["board/Fan 2"].spent.len() <= MAX_BUCKETS);
    }

    #[test]
    fn a_hot_moment_or_a_slower_spell_resets_the_ten_minutes() {
        let w = FanWatch::default();
        run(&w, 0, 100, 45.0, |_| vec![fan("Fan 2", 600)]);
        run(&w, 105, 500, 45.0, |_| vec![fan("Fan 2", 1500)]);
        run(&w, 610, 10, 70.0, |_| vec![fan("Fan 2", 1500)]); // not cool any more
        run(&w, 625, 400, 45.0, |_| vec![fan("Fan 2", 1500)]);
        assert!(w.fact(1025).loud.is_empty(), "only 400 s since it was cool again");
        run(&w, 1030, 250, 45.0, |_| vec![fan("Fan 2", 1500)]);
        assert_eq!(w.fact(1280).loud.len(), 1);
    }

    #[test]
    fn old_readings_are_not_talked_about() {
        let w = FanWatch::default();
        run(&w, 0, 100, 45.0, |_| vec![fan("Fan 2", 600)]);
        run(&w, 105, 700, 45.0, |_| vec![fan("Fan 2", 1500)]);
        assert_eq!(w.fact(805).loud.len(), 1);
        assert_eq!(w.fact(805 + 3600), FanFact::default());
        assert_eq!(FanWatch::default().fact(100), FanFact::default());
    }

    /// Ten o'clock in the morning of a local day.
    fn at(day: i64) -> i64 {
        let t = day * 86_400 + 36_000;
        t - crate::timeutil::local_offset_s(t)
    }

    fn knows(dir: &std::path::Path) -> Arc<FanWatch> {
        placed(dir, "the board")
    }

    fn placed(dir: &std::path::Path, place: &str) -> Arc<FanWatch> {
        let place = place.to_string();
        Arc::new(FanWatch::default().remembering(dir.join(fandays::FILE), Box::new(move |_| Some(place.clone()))))
    }

    /// One session: readings every 5 s from `from` for `secs`, with the fans the collector would hand over (one that reads
    /// 0 is left out until it turned, unless it is expected). The time and the facts at the end come back.
    fn session(w: &FanWatch, from: i64, secs: i64, cpu_c: f32, fans: impl Fn(i64) -> Vec<Fan>) -> (i64, FanFact) {
        let mut t = from;
        while t < from + secs {
            let mut now = fans(t - from);
            now.retain(|f| f.rpm > 0 || w.inner.lock().unwrap().fans.contains_key(&f.id) || !f.graphics && w.expects(&f.id, &f.label, t * 1000));
            w.update(&sample(t, cpu_c, now));
            t += 5;
        }
        (t, w.fact(t - 5))
    }

    /// Seven days (100 to 106) of two hours, each a session of its own.
    fn week(dir: &std::path::Path, fans: impl Fn(i64) -> Vec<Fan>) {
        for d in 100..107 {
            let w = knows(dir);
            let (_, f) = session(&w, at(d), 7200, 45.0, &fans);
            assert!(f.stopped.is_empty(), "day {d}: {f:?}");
            w.flush();
        }
    }

    fn names(f: &FanFact) -> Vec<(&str, bool)> {
        f.stopped.iter().map(|s| (s.label.as_str(), s.hot)).collect()
    }

    fn two(a: u32, b: u32) -> Vec<Fan> {
        vec![fan("Case Fan 2", a), fan("Fan 3", b)]
    }

    #[test]
    fn a_fan_that_turned_every_day_is_told_three_minutes_after_it_stops_however_cool() {
        let dir = tempfile::tempdir().unwrap();
        week(dir.path(), |_| two(800, 700));
        let w = knows(dir.path());
        let (t, f) = session(&w, at(107), 1000, 45.0, |_| two(800, 700));
        assert!(f.stopped.is_empty());
        let (t, f) = session(&w, t, 170, 45.0, |_| two(0, 700));
        assert!(f.stopped.is_empty(), "not yet three minutes");
        let (t, f) = session(&w, t, 20, 45.0, |_| two(0, 700));
        let s = &f.stopped[0];
        assert_eq!((names(&f), s.always, s.last_day, s.part.as_str(), s.temp_c, s.named), (vec![("Case Fan 2", false)], true, None, PROCESSOR, 45.0, false));
        // It turns again: the card goes at once, and it is not a fan that always turns any more.
        let (t, f) = session(&w, t, 10, 45.0, |_| two(800, 700));
        assert!(f.stopped.is_empty());
        let (t, _) = session(&w, t, 600, 45.0, |_| two(800, 700));
        let (_, f) = session(&w, t, 3000, 45.0, |_| two(0, 700));
        assert!(f.stopped.is_empty(), "{f:?}");
    }

    #[test]
    fn one_that_is_dead_from_the_first_reading_on_is_told_after_five_minutes_and_every_day_after() {
        let dir = tempfile::tempdir().unwrap();
        week(dir.path(), |_| two(800, 700));
        for d in [107, 108, 160] {
            let w = knows(dir.path());
            let (t, f) = session(&w, at(d), 295, 40.0, |_| two(0, 700));
            assert!(f.stopped.is_empty(), "{d}: {f:?}");
            let (t, f) = session(&w, t, 20, 40.0, |_| two(0, 700));
            assert_eq!((names(&f), f.stopped[0].last_day), (vec![("Case Fan 2", false)], Some(106)), "{d}");
            assert_eq!(w.name_of("board/Case Fan 2").as_deref(), Some("Case Fan 2"));
            // In the heat it is the heat's card, and there is only one. Before, such a fan was never told at all.
            let (t, f) = session(&w, t, 1000, 80.0, |_| two(0, 700));
            assert_eq!((names(&f), f.stopped[0].always), (vec![("Case Fan 2", true)], true), "{d}");
            assert!(f.stopped[0].temp_c > 79.0);
            // Cool again: back to what is known without the heat.
            let (_, f) = session(&w, t, 2000, 45.0, |_| two(0, 700));
            assert_eq!(names(&f), [("Case Fan 2", false)], "{d}");
            w.flush();
        }
    }

    #[test]
    fn a_wake_up_and_a_sensor_driver_that_comes_late_get_five_minutes() {
        let dir = tempfile::tempdir().unwrap();
        week(dir.path(), |_| two(800, 700));
        let w = knows(dir.path());
        let (t, _) = session(&w, at(107), 1000, 45.0, |_| two(800, 700));
        // Asleep for an hour; the fan starts four minutes after the rest.
        let (t, f) = session(&w, t + 3600, 240, 45.0, |_| two(0, 700));
        assert!(f.stopped.is_empty());
        let (t, _) = session(&w, t, 900, 45.0, |_| two(800, 700));
        // The driver is unloaded: no fan is accused of being gone.
        let (t, f) = session(&w, t, 1800, 45.0, |_| vec![]);
        assert!(f.stopped.is_empty());
        let (t, f) = session(&w, t, 295, 45.0, |_| two(0, 700));
        assert!(f.stopped.is_empty());
        let (_, f) = session(&w, t, 20, 45.0, |_| two(0, 700));
        assert_eq!(names(&f), [("Case Fan 2", false)], "a dead one is told all the same");
        // Asleep and dead: it was dead before, and is told again after the five minutes.
        let (t, f) = session(&w, t + 7200, 295, 45.0, |_| two(0, 700));
        assert!(f.stopped.is_empty());
        assert_eq!(names(&session(&w, t, 20, 45.0, |_| two(0, 700)).1), [("Case Fan 2", false)]);
    }

    #[test]
    fn single_false_readings_change_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let flicker = |t: i64| two(if t % 300 == 0 { 0 } else { 800 }, 700);
        week(dir.path(), flicker);
        let w = knows(dir.path());
        let (t, _) = session(&w, at(107), 1000, 45.0, flicker);
        assert_eq!(names(&session(&w, t, 200, 45.0, |_| two(0, 700)).1), [("Case Fan 2", false)]);
        // And one false speed does not take a dead fan's standing still away.
        let (_, f) = session(&w, t + 200, 100, 45.0, |t| two(if t == 50 { 800 } else { 0 }, 700));
        assert_eq!(names(&f), [("Case Fan 2", false)]);
    }

    #[test]
    fn in_the_first_week_and_without_a_file_only_the_heat_speaks() {
        let dir = tempfile::tempdir().unwrap();
        for d in 100..106 {
            let w = knows(dir.path());
            session(&w, at(d), 7200, 45.0, |_| two(800, 700));
            w.flush();
        }
        for w in [knows(dir.path()), Arc::new(FanWatch::default())] {
            let (t, _) = session(&w, at(106), 1000, 45.0, |_| two(800, 700));
            let (t, f) = session(&w, t, 3000, 45.0, |_| two(0, 700));
            assert!(f.stopped.is_empty(), "{f:?}");
            assert_eq!(names(&session(&w, t, 1000, 80.0, |_| two(0, 700)).1), [("Case Fan 2", true)], "as before");
        }
    }

    #[test]
    fn a_fan_that_rests_is_never_said_to_always_turn() {
        let dir = tempfile::tempdir().unwrap();
        // It rests for half an hour in the middle of each session; the other one only on the first day.
        for d in 100..110 {
            let w = knows(dir.path());
            session(&w, at(d), 7200, 45.0, |t| two(if (3000..4800).contains(&t) { 0 } else { 800 }, if d == 100 && (3600..5000).contains(&t) { 0 } else { 700 }));
            w.flush();
        }
        let w = knows(dir.path());
        let (_, f) = session(&w, at(110), 3000, 45.0, |_| two(0, 0));
        assert!(f.stopped.is_empty(), "{f:?}");
        assert!(w.inner.lock().unwrap().fans.is_empty(), "and it is left out until it turns, as before");
    }

    #[test]
    fn fans_of_one_chip_that_stop_together_are_not_told_and_a_single_dead_one_beside_them_is() {
        let dir = tempfile::tempdir().unwrap();
        let four = |a, b, c, d| vec![fan("Fan 1", a), fan("Fan 2", b), fan("Fan 3", c), on("hub", "Fan 1", d)];
        week(dir.path(), |_| four(800, 800, 800, 800));
        // The board's sensor reads 0 for all; the hub's fan is told.
        let w = knows(dir.path());
        let (t, _) = session(&w, at(107), 1000, 45.0, |_| four(800, 800, 800, 800));
        let (t, f) = session(&w, t, 600, 45.0, |_| four(0, 0, 0, 0));
        assert_eq!(names(&f), [("Fan 1 (hub)", false)]);
        // In the heat each of them is told.
        assert_eq!(session(&w, t, 1000, 95.0, |_| four(0, 0, 0, 0)).1.stopped.len(), 4);
        // Two of three from the same moment on, one ten seconds after the other: not said. A third later: told.
        let w = knows(dir.path());
        let (t, _) = session(&w, at(107), 1000, 45.0, |_| four(800, 800, 800, 800));
        let (t, f) = session(&w, t, 600, 45.0, |t| four(0, if t < 10 { 800 } else { 0 }, 800, 800));
        assert!(f.stopped.is_empty(), "{f:?}");
        assert_eq!(names(&session(&w, t, 600, 45.0, |_| four(0, 0, 0, 800)).1), [("Fan 3", false)]);
        // Once one of the two turns again, the sensor is not at fault: the other one is told.
        assert_eq!(names(&session(&w, t, 600, 45.0, |t| four(0, if t < 100 { 0 } else { 800 }, 800, 800)).1), [("Fan 1 (board)", false)]);
    }

    #[test]
    fn a_dead_fan_is_told_beside_one_that_rests_and_beside_one_that_was_dead_before() {
        let dir = tempfile::tempdir().unwrap();
        // Fan 3 rests every day; Case Fan 2 dies while the PC is off, so both read 0 from the start.
        let rests = |t: i64| if t < 3000 { 0 } else { 700 };
        week(dir.path(), |t| two(800, rests(t)));
        let w = knows(dir.path());
        assert_eq!(names(&session(&w, at(107), 320, 45.0, |t| two(0, rests(t))).1), [("Case Fan 2", false)]);
        // Or it dies while the PC sleeps, and Fan 3 rests from the wake-up on: the same moment, but one of them rests anyway.
        let w = knows(dir.path());
        let (t, _) = session(&w, at(107), 4000, 45.0, |t| two(800, rests(t)));
        assert_eq!(names(&session(&w, t + 3600, 320, 45.0, |t| two(0, rests(t))).1), [("Case Fan 2", false)]);
        // Both always turned; one dies today, the other one overnight.
        let dir = tempfile::tempdir().unwrap();
        week(dir.path(), |_| two(800, 700));
        let w = knows(dir.path());
        let (_, f) = session(&w, at(107), 4000, 45.0, |t| two(if t < 1000 { 800 } else { 0 }, 700));
        assert_eq!(names(&f), [("Case Fan 2", false)]);
        w.flush();
        let w = knows(dir.path());
        assert_eq!(names(&session(&w, at(108), 320, 45.0, |_| two(0, 0)).1), [("Case Fan 2", false), ("Fan 3", false)]);
    }

    #[test]
    fn on_another_board_or_under_another_name_a_fan_is_learned_anew() {
        let dir = tempfile::tempdir().unwrap();
        week(dir.path(), |_| two(800, 700));
        let file = std::fs::read(dir.path().join(fandays::FILE)).unwrap();
        let w = placed(dir.path(), "another board");
        let (t, f) = session(&w, at(107), 1000, 45.0, |_| two(0, 700));
        assert!(f.stopped.is_empty() && !w.inner.lock().unwrap().fans.contains_key("board/Case Fan 2"), "{f:?}");
        assert!(session(&w, t, 1000, 45.0, |_| two(0, 0)).1.stopped.is_empty());
        // A name the driver gives it since an update.
        std::fs::write(dir.path().join(fandays::FILE), &file).unwrap();
        let renamed = |rpm| vec![Fan { label: "Pump".into(), ..fan("Case Fan 2", rpm) }];
        assert!(session(&knows(dir.path()), at(107), 1000, 45.0, |_| renamed(0)).1.stopped.is_empty());
        // The system names no place for its chip: not remembered, not told.
        let nowhere = Arc::new(FanWatch::default().remembering(dir.path().join("other.json"), Box::new(|_| None)));
        for d in 100..108 {
            session(&nowhere, at(d), 7200, 45.0, |_| two(800, 700));
        }
        assert!(session(&nowhere, at(108), 1000, 45.0, |t| two(if t < 300 { 800 } else { 0 }, 700)).1.stopped.is_empty());
    }

    #[test]
    fn a_graphics_cards_own_fan_is_never_remembered() {
        let dir = tempfile::tempdir().unwrap();
        week(dir.path(), |_| vec![on("amdgpu", "GPU Fan", 900)]);
        let w = knows(dir.path());
        assert!(!dir.path().join(fandays::FILE).exists());
        assert!(session(&w, at(107), 1000, 45.0, |t| vec![on("amdgpu", "GPU Fan", if t < 300 { 900 } else { 0 })]).1.stopped.is_empty());
    }

    #[test]
    fn the_processors_fan_comes_first_and_one_said_to_rest_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let fans = |a, b| vec![fan("Case Fan 2", a), on("cooler", "CPU Fan", b)];
        week(dir.path(), |_| fans(800, 900));
        let w = knows(dir.path());
        let (t, _) = session(&w, at(107), 1000, 45.0, |_| fans(800, 900));
        let (t, f) = session(&w, t, 200, 45.0, |_| fans(0, 0));
        assert_eq!(names(&f), [("CPU Fan", false), ("Case Fan 2", false)]);
        assert_eq!((f.stopped[0].named, f.stopped[0].again, f.stopped[1].again), (true, (PROCESSOR, HOT_C), (PROCESSOR, TOP_C)));
        // Both may rest. While it is cool nothing is said; the processor's own is told again once that is warm.
        let quiet: BTreeMap<String, String> = [("cooler/CPU Fan", "CPU Fan"), ("board/Case Fan 2", "Case Fan 2")].map(|(a, b)| (a.to_string(), b.to_string())).into();
        assert!(f.without(&quiet).stopped.is_empty());
        w.leave("cooler/CPU Fan");
        assert!(names(&w.fact(t - 5)) == [("Case Fan 2", false)], "what it did before is forgotten");
        let (_, f) = session(&w, t, 100, 75.0, |_| fans(0, 0));
        assert_eq!(names(&f.without(&quiet)), [("CPU Fan", true)]);
        w.flush();
        assert!(!fandays::load(&dir.path().join(fandays::FILE)).fans.contains_key("cooler/CPU Fan"));
    }

    #[test]
    fn nothing_is_called_cool_when_the_heat_is_not_known() {
        let dir = tempfile::tempdir().unwrap();
        week(dir.path(), |_| two(800, 700));
        let w = knows(dir.path());
        let mut f = FanFact::default();
        for n in 0..100 {
            w.update(&Sample { cpu: CpuView { temp_c: None, ..sample(0, 0.0, vec![]).cpu }, ..sample(at(107) + n * 5, 0.0, two(if n < 20 { 800 } else { 0 }, 700)) });
            f = w.fact(at(107) + n * 5);
        }
        assert_eq!((names(&f), f.stopped[0].part.as_str()), (vec![("Case Fan 2", false)], ""));
    }

    #[test]
    fn it_is_written_seldom_by_a_worker_and_not_while_it_may_not() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(fandays::FILE);
        let w = knows(dir.path());
        let settled = |w: &Arc<FanWatch>| while w.flight.load(std::sync::atomic::Ordering::SeqCst) { std::thread::sleep(std::time::Duration::from_millis(5)) };
        let mut writes = vec![];
        for n in 0..(5 * 3600 / 5) {
            let t = at(100) + n * 5;
            w.update(&sample(t, 45.0, two(800, 700)));
            // From the first write on, half an hour in which it may not.
            w.tick(t, || (1800..3600).contains(&(n * 5)));
            settled(&w);
            if path.exists() {
                writes.push(n * 5);
                std::fs::remove_file(&path).unwrap();
            }
        }
        assert_eq!(writes, [1205, 3600, 4800], "and after the first hour of a day nothing more");
        // At quit what is left is written, once.
        w.flush();
        assert!(path.exists());
        std::fs::remove_file(&path).unwrap();
        w.flush();
        assert!(!path.exists(), "nothing new");
    }

    #[test]
    fn a_fan_that_rests_on_whole_days_is_never_said_to_turn_every_day() {
        let dir = tempfile::tempdir().unwrap();
        // It turns all day on one day and reads 0 all day on the next.
        for d in 100..130 {
            let w = knows(dir.path());
            let (_, f) = session(&w, at(d), 7200, 45.0, |_| two(if d % 2 == 0 { 2400 } else { 0 }, 700));
            assert!(f.stopped.is_empty(), "day {d}: {f:?}");
            w.flush();
        }
        // One that turned for a week, rested for five and turned for another one has rested too.
        let dir = tempfile::tempdir().unwrap();
        week(dir.path(), |_| two(800, 700));
        for d in 107..160 {
            let w = knows(dir.path());
            let rests = (107..142).contains(&d) || d >= 152;
            let (_, f) = session(&w, at(d), 4000, 45.0, |_| two(if rests { 0 } else { 800 }, 700));
            // The first rest of all cannot be told from a dead fan.
            assert_eq!(f.stopped.len(), usize::from(d < 142), "day {d}: {f:?}");
            w.flush();
        }
    }

    #[test]
    fn a_long_rest_of_one_that_is_not_known_to_always_turn_is_not_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        // Three days are not enough to know it, then it rests for five weeks and turns for ten days.
        for d in 100..150 {
            let w = knows(dir.path());
            let (_, f) = session(&w, at(d), 4000, 45.0, |_| two(if (103..138).contains(&d) || d == 149 { 0 } else { 800 }, 700));
            assert!(f.stopped.is_empty(), "day {d}: {f:?}");
            w.flush();
        }
    }

    #[test]
    fn a_rest_before_a_sleep_counts_when_the_fan_turns_only_a_while_after_waking() {
        let dir = tempfile::tempdir().unwrap();
        for d in 100..107 {
            let w = knows(dir.path());
            session(&w, at(d), 3600, 45.0, |_| two(0, 700));
            session(&w, at(d) + 7200, 7200, 45.0, |t| two(if t < 60 { 0 } else { 900 }, 700));
            w.flush();
        }
        let (_, f) = session(&knows(dir.path()), at(107), 3600, 45.0, |_| two(0, 700));
        assert!(f.stopped.is_empty(), "{f:?}");
    }

    #[test]
    fn a_dead_fan_stays_told_for_months_also_with_a_loose_plug() {
        for twitch in [0, 20, 40] {
            let dir = tempfile::tempdir().unwrap();
            week(dir.path(), |_| two(800, 700));
            for d in 107..170 {
                let w = knows(dir.path());
                // The plug lets it turn for some seconds, three times in each session.
                let (_, f) = session(&w, at(d), 4000, 45.0, |t| two(if t % 1300 >= 1000 && t % 1300 < 1000 + twitch { 800 } else { 0 }, 700));
                assert_eq!((names(&f), f.stopped.first().and_then(|s| s.last_day)), (vec![("Case Fan 2", false)], Some(106)), "day {d}, {twitch} s");
                w.flush();
            }
        }
    }

    #[test]
    fn a_table_full_of_fans_of_another_pc_makes_room() {
        let dir = tempfile::tempdir().unwrap();
        week(dir.path(), |_| two(800, 700));
        let path = dir.path().join(fandays::FILE);
        let mut d = fandays::load(&path);
        let stranger = fandays::Fan { place: "elsewhere".into(), read_on: 107, ..d.fans["board/Fan 3"].clone() };
        // This PC's own dead fan was read last before all of them; the other one is not in the file.
        d.fans.remove("board/Fan 3");
        (0..64).for_each(|n| _ = d.fans.insert(format!("a{n}/fan1"), stranger.clone()));
        fandays::save(&path, &d).unwrap();
        for d in 108..116 {
            let w = knows(dir.path());
            let (_, f) = session(&w, at(d), 4000, 45.0, |t| two(0, if d == 115 && t > 1000 { 0 } else { 700 }));
            assert_eq!(f.stopped.len(), if d == 115 { 2 } else { 1 }, "day {d}: {f:?}");
            w.flush();
        }
        let left = fandays::load(&path).fans;
        assert_eq!(left.keys().collect::<Vec<_>>(), ["board/Case Fan 2", "board/Fan 3"]);
    }

    #[test]
    fn it_may_rest_is_said_of_the_fan_in_that_place_only() {
        let dir = tempfile::tempdir().unwrap();
        let quiet: BTreeMap<String, String> = [("board/Case Fan 2".to_string(), "Case Fan 2".to_string())].into();
        let hot = |w: &FanWatch, d: i64| {
            let (t, _) = session(w, at(d), 1000, 60.0, |_| two(800, 700));
            session(w, t, 1000, 80.0, |_| two(0, 700)).1.without(&w.still_meant(quiet.clone())).stopped.len()
        };
        // Left alone by a version that did not keep the place: it holds as it did.
        let w = placed(dir.path(), "socket 1");
        assert_eq!(hot(&w, 100), 0);
        w.leave("board/Case Fan 2");
        w.flush();
        assert_eq!(hot(&placed(dir.path(), "socket 1"), 101), 0);
        // The other one of two equal hubs has the id now: that one is told.
        let w = placed(dir.path(), "socket 2");
        assert_eq!(hot(&w, 102), 1);
        w.flush();
        assert_eq!(hot(&placed(dir.path(), "socket 1"), 103), 0, "and the first one is still left alone");
    }

    #[test]
    fn with_more_fans_than_are_kept_their_places_are_not_looked_up_over_and_over() {
        let dir = tempfile::tempdir().unwrap();
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = asked.clone();
        let w = Arc::new(FanWatch::default().remembering(dir.path().join(fandays::FILE), Box::new(move |_| {
            count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Some("here".into())
        })));
        let all: Vec<_> = (0..80).map(|n| fan(&format!("Fan {n}"), if n % 2 == 0 { 800 } else { 0 })).collect();
        session(&w, at(100), 3000, 45.0, |_| all.clone());
        let n = asked.load(std::sync::atomic::Ordering::Relaxed);
        assert!((80..=80 + fandays::MAX_FANS).contains(&n), "{n}");
    }

    #[test]
    fn a_fan_whose_place_is_not_known_any_more_can_be_left_alone_again() {
        let dir = tempfile::tempdir().unwrap();
        let quiet: BTreeMap<String, String> = [("board/Case Fan 2".to_string(), "Case Fan 2".to_string())].into();
        let w = placed(dir.path(), "socket 1");
        session(&w, at(100), 100, 45.0, |_| two(800, 700));
        w.leave("board/Case Fan 2");
        w.flush();
        let w = Arc::new(FanWatch::default().remembering(dir.path().join(fandays::FILE), Box::new(|_| None)));
        session(&w, at(101), 100, 45.0, |_| two(800, 700));
        assert!(w.still_meant(quiet.clone()).is_empty());
        w.leave("board/Case Fan 2");
        assert_eq!(w.still_meant(quiet.clone()), quiet);
    }
}
