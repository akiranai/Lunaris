//! What a processor's or a card's temperature says over time, besides being over a level: heat that came without more
//! work to explain it (a pump or a fan has stopped), and heat with little to do. Pure rules.

use crate::alerts::Kind;
use crate::heat::{Known, Lines, Spot, Why};
use std::collections::VecDeque;

/// How busy things are, as far as it is known: how many threads' worth of work the processor does (1 is one thread kept
/// busy) and its busiest thread in percent, the part's own graphics load (for a processor that of the graphics built into
/// it: one chip) and the card's power in watts.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Work {
    pub threads: Option<f32>,
    pub busiest: Option<f32>,
    pub card: Option<f32>,
    pub watts: Option<f32>,
}

/// Below this a part has little to do, in percent (one busy thread is enough to make a processor hot).
const LITTLE: f32 = 40.0;
/// From here on a thread has no more to give, in percent (the busiest one of a game is at 85 to 95).
const FULL: f32 = 97.0;

impl Work {
    /// The average of some, each counted as much as its weight says.
    fn mean(of: &[(f64, Work)]) -> Work {
        let one = |f: fn(&Work) -> Option<f32>| {
            let (all, sum) = of.iter().filter_map(|(weight, w)| Some((weight, f(w)?))).fold((0.0, 0.0), |(all, sum), (weight, v)| (all + weight, sum + weight * f64::from(v)));
            (all > 0.0).then(|| (sum / all) as f32)
        };
        Work { threads: one(|w| w.threads), busiest: one(|w| w.busiest), card: one(|w| w.card), watts: one(|w| w.watts) }
    }

    /// Without the figure that counts for this part nothing can be said about its work.
    fn is_known(&self, kind: Kind) -> bool {
        if kind == Kind::CpuHot { self.busiest.is_some() } else { self.card.is_some() }
    }

    /// A laptop cools its card and its processor together, so a card has little to do only while the processor has.
    fn is_little(&self, kind: Kind) -> bool {
        self.is_known(kind) && [self.busiest, self.card].into_iter().flatten().all(|b| b < LITTLE)
    }

    /// Clearly more work than before. Heat above the room's grows with power, so a jump of 15 degrees takes about a third
    /// more of it. At its limit a chip is so slow that a little work takes most of a thread: that is no more work, so a single
    /// thread counts from 60 percent, and all of them together from two threads' worth. Next to a thread that was busy
    /// already another one makes a processor much hotter.
    fn is_more_than(&self, before: &Work, kind: Kind) -> bool {
        let up = |now: Option<f32>, was: Option<f32>, by: f32, times: f32, least: f32| now.zip(was).is_some_and(|(n, w)| n >= w + by && n >= w * times && n >= least);
        let one_was_busy = kind == Kind::CpuHot && before.busiest.is_some_and(|b| b >= 60.0);
        up(self.threads, before.threads, 2.0, 1.33, 0.0)
            || one_was_busy && up(self.threads, before.threads, 0.6, 1.2, 0.0)
            || up(self.busiest, before.busiest, 25.0, 1.33, 60.0)
            || up(self.card, before.card, 25.0, 1.33, 50.0)
            || up(self.watts, before.watts, 15.0, 1.33, 0.0)
    }
}

/// A dip this short does not end a stretch (a chip at its limit wavers by a few degrees).
const DIP_MS: i64 = 15_000;

/// How long something has been so, dips aside.
#[derive(Debug, Default)]
struct Since {
    from: Option<i64>,
    dip: Option<i64>,
}

impl Since {
    /// `from`: when it began, if it is new. How long it has lasted, in milliseconds; None when it is not so.
    fn step(&mut self, now: i64, holds: bool, from: i64) -> Option<i64> {
        if holds {
            self.dip = None;
            self.from.get_or_insert(from);
        } else if now - *self.dip.get_or_insert(now) >= DIP_MS {
            self.from = None;
        }
        self.from.map(|f| now - f)
    }
}

/// "A jump": this many degrees (15, as they are shown) within this long.
const JUMP_C: f64 = 14.5;
const JUMP_MS: i64 = 180_000;
/// It is measured from the calmest stretch of this length: a moment's dip in the middle of hard work is no start of a jump.
const CALM_MS: i64 = 20_000;
/// Heat follows work slowly: a cooler warms up for minutes after a game starts. So a climb is followed back to where it
/// began, for as long as it was cooler by this much half a minute earlier, and the work of that moment is what counts.
const CLIMB_C: f64 = 2.0;
const CLIMB_MS: i64 = 30_000;
const SEEN_MS: i64 = 12 * 60_000;
/// Heat goes down when it fell by this much in this long.
const LEFT_C: f64 = 1.0;
const LEFT_MS: i64 = 120_000;
/// After the end of the work it is given this long to begin.
const LEFT_FOR_MS: i64 = 60_000;
/// The reading of the work can come a little after the heat it makes, so the verdict waits this long.
const VERDICT_MS: i64 = 10_000;
/// How long until each is told: "worth a look" and "not good".
const NOTICE_MS: i64 = 30_000;
const JUMP_ALARM_MS: i64 = 120_000;
const IDLE_ALARM_MS: i64 = 180_000;

/// A climb that came without more work: from which temperature, and when it had gone up by a jump.
#[derive(Debug, Clone, Copy)]
struct Jumped {
    low: f64,
    at: i64,
}

#[derive(Debug, Default)]
pub struct Track {
    /// The readings of the last minutes, for a processor or a card.
    seen: VecDeque<(i64, f64, Work)>,
    jumped: Option<Jumped>,
    jump: Since,
    /// The work while it was last cool; unknown once more work than that had made it hot.
    cool: Work,
    /// What little there was to do when it got hot, or since the work ended (and since when it has).
    little: Option<Work>,
    ended: Option<i64>,
    idle: Since,
    idle_at: Since,
    spot: Since,
    spot_past: Since,
}

impl Track {
    /// One reading; the reasons to say "worth a look" and "not good" that are no level.
    pub fn step(&mut self, now: i64, kind: Kind, value: f64, l: &Lines, known: &Known) -> [Option<Why>; 2] {
        if kind == Kind::DriveHot {
            return [None; 2];
        }
        self.seen.push_back((now, value, known.work));
        while self.seen.front().is_some_and(|(t, ..)| now - t > SEEN_MS) {
            self.seen.pop_front();
        }
        if value >= l.hot && known.work.is_known(kind) && self.jumped.is_none() {
            self.jumped = self.look_back(now, l.hot, kind);
        }
        let jumped = self.jumped;
        let jump = self.jump.step(now, jumped.is_some_and(|j| value >= (j.low + JUMP_C).max(l.hot) - 5.0), jumped.map_or(now, |j| j.at));
        if jump.is_none() {
            self.jumped = None;
        }

        // Judged by the work from before it got hot: at its limit a chip is so slow that a little work takes all of a thread.
        let lately = self.work(now, CALM_MS - 1);
        if value < l.hot {
            (self.cool, self.little, self.ended) = (lately, None, None);
        } else if self.little.unwrap_or(self.cool).is_known(kind) && lately.is_more_than(&self.little.unwrap_or(self.cool), kind) {
            (self.cool, self.little, self.ended) = (Work::default(), None, None);
        } else if self.little.is_none() && self.cool.is_little(kind) {
            self.little = Some(self.cool);
        } else if !lately.is_little(kind) {
            self.ended = None;
        } else if self.little.is_none() && now - *self.ended.get_or_insert(now) >= LEFT_FOR_MS {
            self.little = Some(lately);
        }
        // Heat that is left over from work goes down.
        let falls = self.calm(now - LEFT_MS).zip(self.calm(now)).is_some_and(|(was, is)| is <= was - LEFT_C);
        let idle = self.little.is_some() && !falls;
        let idle_for = self.idle.step(now, idle, now);
        let idle_at = self.idle_at.step(now, idle && value >= l.at.unwrap_or(l.very_hot).min(l.very_hot), now);
        let near = |past: bool| known.spots.into_iter().flatten().find(|s| if past { s.limit.critical.is_some_and(|c| s.value >= c) } else { s.value >= s.limit.max - 2.0 });
        let (warm, very) = (near(false), near(true));
        let spot = self.spot.step(now, warm.is_some(), now);
        let spot_past = self.spot_past.step(now, very.is_some(), now);

        let held = |time: Option<i64>, long: i64| time.is_some_and(|t| t >= long);
        let jump_why = jumped.map(|j| Why::Jump { from: j.low });
        let spot_why = |s: Option<Spot>| s.or(warm).map(|s| Why::Spot(s.name, s.value, s.limit.max));
        let first = |all: [Option<Why>; 3]| all.into_iter().flatten().next();
        [
            first([jump_why.filter(|_| held(jump, NOTICE_MS)), held(idle_for, NOTICE_MS).then_some(Why::Idle), spot_why(None).filter(|_| held(spot, NOTICE_MS))]),
            first([
                jump_why.filter(|_| held(jump, JUMP_ALARM_MS)),
                held(idle_at, IDLE_ALARM_MS).then_some(Why::Idle),
                spot_why(very).filter(|_| held(spot_past, NOTICE_MS)),
            ]),
        ]
    }

    /// The readings of the `long` milliseconds that end at `t`.
    fn until(&self, t: i64, long: i64) -> impl DoubleEndedIterator<Item = &(i64, f64, Work)> + Clone {
        let place = |t: i64| self.seen.partition_point(|x| x.0 <= t);
        self.seen.range(place(t - long - 1)..place(t))
    }

    /// The average work of the `long` milliseconds that end at `t`.
    fn work(&self, t: i64, long: i64) -> Work {
        Work::mean(&self.until(t, long).map(|x| (1.0, x.2)).collect::<Vec<_>>())
    }

    /// The time of the last reading up to `t`; None before the first one.
    fn last(&self, t: i64) -> Option<i64> {
        self.until(t, SEEN_MS).next_back().map(|x| x.0)
    }

    /// The highest reading of the `CALM_MS` that end with the last one up to `t`.
    fn calm(&self, t: i64) -> Option<f64> {
        self.until(self.last(t)?, CALM_MS).map(|x| x.1).reduce(f64::max)
    }

    /// Looks for a climb in the last three minutes, and whether more work explains it.
    fn look_back(&self, now: i64, hot: f64, kind: Kind) -> Option<Jumped> {
        let (least, most) = self.until(now, JUMP_MS).fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(x.1), b.max(x.1)));
        if most - least < JUMP_C {
            return None;
        }
        let calm: Vec<(i64, f64)> = self.until(now, JUMP_MS).filter_map(|x| Some((x.0, self.calm(x.0)?))).collect();
        let low = calm.iter().map(|c| c.1).reduce(f64::min)?;
        let begun = calm.iter().rev().find(|c| c.1 <= low + 1.0)?.0;
        let mut origin = begun;
        while self.calm(origin - CLIMB_MS).zip(self.calm(origin)).is_some_and(|(was, is)| was <= is - CLIMB_C) {
            origin = self.last(origin - CLIMB_MS)?;
        }
        // After a start or a sleep the first readings are cool while the work may have been there all along: without a
        // while before the climb nothing is known about what it was.
        self.calm(origin - CLIMB_MS)?;
        let before = self.work(origin, CALM_MS);
        // A thread that is full already cannot show heavier work.
        if kind == Kind::CpuHot && before.busiest.is_some_and(|b| b >= FULL) {
            return None;
        }
        let climb: Vec<&(i64, f64, Work)> = self.until(now, now - begun - 1).collect();
        let at = climb.iter().find(|x| x.1 >= (low + JUMP_C).max(hot)).map(|x| x.0).filter(|t| now - t >= VERDICT_MS)?;
        // The work while it climbed: each reading counts for as many degrees as it added. A reading of the work can come a
        // little later than the heat it makes, so the higher one of two is taken.
        let (mut top, mut during) = (low, Vec::new());
        for (i, x) in climb.iter().enumerate().take_while(|(_, x)| x.0 <= at) {
            if x.1 > top {
                let next = climb.get(i + 1).map_or(x.2, |n| n.2);
                let more = |a: Option<f32>, b: Option<f32>| a.zip(b).map(|(a, b)| a.max(b)).or(a);
                let work = Work { threads: more(x.2.threads, next.threads), busiest: more(x.2.busiest, next.busiest), card: more(x.2.card, next.card), watts: more(x.2.watts, next.watts) };
                during.push((x.1 - top, work));
                top = x.1;
            }
        }
        (!Work::mean(&during).is_more_than(&before, kind)).then_some(Jumped { low, at })
    }
}
