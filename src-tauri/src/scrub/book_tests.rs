use super::*;
use crate::scrub::run;

const A: [Spot; 5] = [[1, 11], [2, 12], [3, 13], [4, 14], [5, 15]];

fn id(n: u64) -> Id {
    ("boot".into(), n)
}

fn at(spot: Spot) -> Place {
    Place { spot, ..Default::default() }
}

/// What a check found: these places left, and the counter moved once for each of them.
fn found(left: &[Spot]) -> Found {
    Found { left: left.iter().map(|s| at(*s)).collect(), counted: left.len() as u64, ..Default::default() }
}

/// The state after the first look, with the check that found the five places of one file, and the counter at 168.
fn first() -> Kept {
    let mut k = Kept::default();
    k.met(&id(100), false, &found(&A), true);
    (k.seen, k.total) = (200, 168);
    k.looked(Some(&[168, 0, 0]), false);
    k
}

fn quiet(n: u64) -> News {
    News { quiet: n, ..Default::default() }
}

#[test]
fn what_was_there_at_the_first_look_is_no_news() {
    let k = first();
    assert_eq!((k.told.len(), k.fresh.len(), k.news(Some(&[168, 0, 0]))), (5, 0, News::default()));
}

#[test]
fn a_check_that_meets_the_same_five_places_moves_the_counter_quietly_and_only_once() {
    let mut k = first();
    // While it runs, as far as it got; then to its end.
    k.met(&id(300), false, &found(&A[..2]), false);
    assert_eq!(k.news(Some(&[170, 0, 0])), quiet(2));
    k.looked(Some(&[170, 0, 0]), false);
    k.met(&id(300), false, &found(&A), true);
    assert_eq!(k.news(Some(&[173, 0, 0])), quiet(3));
    k.looked(Some(&[173, 0, 0]), false);
    k.met(&id(300), false, &found(&A), true);
    assert_eq!(k.news(Some(&[178, 0, 0])), quiet(0), "looked at once more: nothing is given twice");
}

#[test]
fn nothing_is_quiet_when_anything_is_in_doubt() {
    let after = |f: Found, now: Counts| {
        let mut k = first();
        k.met(&id(300), false, &f, true);
        k.news(Some(&now)).quiet
    };
    let five = || found(&A);
    assert_eq!(after(five(), [173, 0, 0]), 5);
    assert_eq!(after(five(), [180, 0, 0]), 5, "what goes beyond the five is told");
    assert_eq!(after(five(), [171, 0, 0]), 3);
    assert_eq!((after(five(), [173, 1, 0]), after(five(), [173, 0, 1])), (0, 0), "old data, or a failed read or write");
    assert_eq!(after(five(), [3, 0, 0]), 0, "the counter was started again");
    assert_eq!(after(Found { counted: 0, ..five() }, [173, 0, 0]), 0, "a kernel that does not count during a check: something else did");
    assert_eq!(after(Found { more: true, ..five() }, [173, 0, 0]), 0, "not every line was written down");
    assert_eq!(after(Found { others: true, ..five() }, [173, 0, 0]), 0, "an ordinary read met damage too");
    assert_eq!(after(Found { own: true, ..five() }, [173, 0, 0]), 0);
    assert_eq!(after(Found { odd: true, noise: true, ..five() }, [173, 0, 0]), 0);
    // A reading that was looked at before gives nothing, and neither does a check from before a restart of Lunaris.
    let mut k = first();
    k.met(&id(300), false, &five(), true);
    assert_eq!(k.news(None).quiet, 0);
    k.met = None;
    assert_eq!(k.news(Some(&[173, 0, 0])).quiet, 0);
    k.looked(Some(&[173, 0, 0]), true);
    k.met(&id(300), false, &five(), true);
    assert_eq!(k.news(Some(&[178, 0, 0])).quiet, 0);
}

#[test]
fn a_new_damaged_place_is_news_and_its_count_is_not_quiet() {
    let mut k = first();
    let more: Vec<Spot> = A.iter().copied().chain([[9, 19], [10, 20]]).collect();
    k.met(&id(300), false, &found(&more), true);
    assert_eq!(k.news(Some(&[175, 0, 0])), News { quiet: 5, places: 2, left: 2, ..Default::default() });
    k.looked(Some(&[175, 0, 0]), true);
    assert_eq!((k.news(None), k.told.len()), (News::default(), 7));
    // The next check meets all seven: no news.
    k.met(&id(400), false, &found(&more), true);
    assert_eq!(k.news(Some(&[182, 0, 0])), quiet(7));
}

#[test]
fn a_place_told_while_the_check_still_runs_does_not_hide_the_next_one() {
    let mut k = first();
    k.met(&id(300), false, &found(&[[9, 19]]), false);
    assert_eq!(k.news(Some(&[169, 0, 0])).places, 1);
    k.looked(Some(&[169, 0, 0]), true);
    k.met(&id(300), false, &found(&[[9, 19], [10, 20]]), false);
    assert_eq!(k.news(Some(&[170, 0, 0])), News { places: 1, left: 1, ..Default::default() });
}

#[test]
fn what_could_not_be_told_yet_stays_to_be_told_and_is_not_quiet_later() {
    let mut k = first();
    k.met(&id(300), false, &Found { own: true, ..found(&[A[0], [9, 19]]) }, true);
    let n = k.news(Some(&[170, 0, 2]));
    assert_eq!(n, News { places: 1, left: 1, own: true, io: true, ..Default::default() });
    // A game is open: looked at, and not told. Afterwards the same reading is looked at once more.
    k.looked(Some(&[170, 0, 2]), false);
    assert_eq!(k.news(None), n);
    k.looked(None, true);
    assert_eq!(k.news(None), News::default());
}

#[test]
fn a_place_that_was_repaired_or_was_gone_and_is_damaged_again_is_news() {
    let mut k = first();
    // The file was deleted: a whole check without them forgets the places.
    let whole = |k: &mut Kept, n: u64, f: &Found, end| {
        k.met(&id(n), false, f, true);
        k.record(Check { id: id(n), ..check(n as i64, end, 0) }.with(f), f);
    };
    whole(&mut k, 300, &found(&[]), End::Finished);
    assert!(k.told.is_empty());
    whole(&mut k, 400, &found(&A[..1]), End::Finished);
    assert_eq!(k.news(Some(&[169, 0, 0])), News { places: 1, left: 1, ..Default::default() });
    // Repaired: told, and told again when the same place breaks again.
    let mut k = Kept { seen: 1, ..Default::default() };
    let fixed = Found { repaired: vec![Place { good_copy: true, ..at(A[0]) }], counted: 1, ..Default::default() };
    k.met(&id(500), true, &fixed, true);
    assert_eq!(k.news(None), News { places: 1, left: 0, ours: true, ..Default::default() });
    k.looked(None, true);
    k.met(&id(500), true, &fixed, true);
    assert_eq!(k.news(None).places, 0, "the same check is told once");
    k.met(&id(600), true, &fixed, true);
    assert_eq!(k.news(None).places, 1);
    // A check that was stopped, or that not every line is there of, says nothing about the places it did not name.
    for (f, end) in [(found(&A[..1]), End::Stopped), (Found { more: true, ..found(&A[..1]) }, End::Finished)] {
        let mut k = first();
        whole(&mut k, 300, &f, end);
        assert_eq!(k.told.len(), 5);
    }
}

#[test]
fn a_place_that_is_told_only_after_a_whole_check_found_it_clean_is_not_known_later() {
    let whole = |k: &mut Kept, n: u64, f: &Found| {
        k.met(&id(n), false, f, true);
        k.record(check(n as i64, End::Finished, 0).with(f), f);
    };
    // A game was open all the time: nothing could be told.
    let mut k = Kept { seen: 1, ..Default::default() };
    whole(&mut k, 300, &found(&A[..2]));
    whole(&mut k, 400, &found(&A[1..2]));
    k.looked(None, false);
    assert_eq!(k.news(None).places, 2, "both are still told");
    k.looked(None, true);
    assert_eq!(k.told, [at(A[1])], "the one that was clean since is damaged no more");
    whole(&mut k, 500, &found(&A[..2]));
    assert_eq!(k.news(None).places, 1);
    // Damaged once more before the first was told: one notice, and then it is known.
    let mut k = Kept { seen: 1, ..Default::default() };
    for (n, f) in [(300, found(&A[..1])), (400, found(&[])), (500, found(&A[..1]))] {
        whole(&mut k, n, &f);
    }
    assert_eq!(k.news(None).places, 1);
    k.looked(None, true);
    whole(&mut k, 600, &found(&A[..1]));
    assert_eq!(k.news(None).places, 0);
}

#[test]
fn a_kernel_that_does_not_count_during_a_check_still_gives_news() {
    let mut k = Kept { seen: 1, ..Default::default() };
    let f = Found { counted: 0, ..found(&A) };
    k.met(&id(100), false, &f, true);
    assert_eq!(k.news(None), News { places: 5, left: 5, ..Default::default() });
    k.looked(None, true);
    k.met(&id(200), false, &f, true);
    assert_eq!(k.news(None), News::default());
}

fn check(began: i64, end: End, left: usize) -> Check {
    Check { id: id(began as u64), began, ended: began + 10, took_s: 10, end, left, drives: 1, of: 1, ..Default::default() }
}

#[test]
fn nothing_found_is_only_said_of_a_whole_check() {
    assert!(check(1, End::Finished, 0).clean());
    for end in [End::Stopped, End::Interrupted, End::Failed, End::CutOff, End::Partly, End::Unknown] {
        assert!(!check(1, end, 0).clean(), "{end:?}");
    }
    let odd = |f: Found| check(1, End::Finished, 0).with(&f).clean();
    assert!(odd(Found::default()) && odd(Found { swap: true, ..Default::default() }));
    for f in [Found { left: vec![at(A[0])], ..Default::default() }, Found { repaired: vec![at(A[0])], ..Default::default() }, Found { own: true, ..Default::default() }, Found { more: true, ..Default::default() }, Found { noise: true, ..Default::default() }, Found { counted: 1, ..Default::default() }] {
        assert!(!odd(f.clone()), "{f:?}");
    }
}

#[test]
fn the_last_finished_check_is_kept_beside_one_that_did_not_finish() {
    let mut k = Kept::default();
    let mut add = |c: Check, places: &[Spot]| {
        let f = found(places);
        k.record(c.with(&f), &f);
        k.clone()
    };
    add(check(1, End::Finished, 0), &[]);
    let k = add(check(100, End::Stopped, 0), &A[..3]);
    assert_eq!((k.finished().unwrap().began, k.last.as_ref().unwrap().began, k.damage().unwrap().began), (1, 100, 100));
    // Somebody else's check that ends well may have gone on from the one that was stopped.
    let k = add(check(200, End::Finished, 0), &[]);
    let last = k.last.as_ref().unwrap();
    assert_eq!((last.earlier, last.clean(), k.finished.is_none(), k.damage().unwrap().open_places()), (3, false, true, 3));
    // Lunaris always starts from the beginning.
    add(check(300, End::CutOff, 0), &A[..1]);
    let k = add(Check { ours: true, ..check(400, End::Finished, 0) }, &[]);
    assert!(k.last.as_ref().unwrap().clean() && k.damage().is_none());
    // One that was written down without its end gets it later.
    add(check(500, End::Unknown, 0), &A[..1]);
    let k = add(check(500, End::Finished, 0), &A[..2]);
    assert_eq!((k.last.as_ref().unwrap().end, k.last.as_ref().unwrap().open_places(), k.finished.clone()), (End::Finished, 2, None));
    // Stopped without a finding after a whole one that found damage: the damage still stands.
    let k = add(check(600, End::Stopped, 0), &[]);
    assert_eq!(k.damage().unwrap().began, 500);
}

#[test]
fn what_was_found_before_a_pause_is_kept_until_a_whole_check_says_otherwise() {
    let file = |p: &str| run::File { path: p.into(), whole: true, copies: false };
    let part = |spot: Spot, name: &str| Found { files: vec![file(name)], ..found(&[spot]) };
    let mut k = Kept::default();
    let mut add = |n: i64, end, ours, f: &Found| {
        k.record(Check { ours, ..check(n, end, 0) }.with(f), f);
        let l = k.last.clone().unwrap();
        (l.left, l.earlier, l.files.iter().chain(&l.earlier_files).map(|f| f.path.clone()).collect::<Vec<_>>())
    };
    add(1, End::Interrupted, false, &part(A[0], "/a"));
    // Paused twice; the place that is met again is counted once.
    assert_eq!(add(2, End::Interrupted, false, &part(A[1], "/b")), (1, 1, vec!["/b".into(), "/a".into()]));
    assert_eq!(add(3, End::Finished, false, &part(A[0], "/a")), (1, 1, vec!["/a".into(), "/b".into()]));
    // Also Lunaris's own check, when it did not get as far this time.
    add(4, End::Interrupted, false, &part(A[2], "/c"));
    assert_eq!(add(5, End::Stopped, true, &found(&[])), (0, 1, vec!["/c".into()]));
    assert_eq!(add(6, End::Finished, true, &found(&[])), (0, 0, vec![]));
}

#[test]
fn the_file_survives_a_restart_a_newer_version_and_damage() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join(FILE);
    let mut b = Book::default();
    let mut k = first();
    k.met = None;
    let f = Found { files: vec![run::File { path: "/home/maren/a.mkv".into(), whole: true, copies: false }], ..found(&A) };
    k.record(check(100, End::Finished, 0).with(&f), &f);
    b.volumes.insert("0123456789".into(), k);
    b.save(&path).unwrap();
    assert_eq!(Book::load(&path), b);
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600, "file names are in it");
    // A word a later version may write is "not known", never "finished".
    let text = std::fs::read_to_string(&path).unwrap().replace("\"finished\"", "\"x\"").replace("\"end\":\"x\"", "\"end\":\"brand_new\"");
    std::fs::write(&path, text).unwrap();
    assert_eq!(Book::load(&path).volumes["0123456789"].last.as_ref().unwrap().end, End::Unknown);
    std::fs::write(&path, "{ not json").unwrap();
    assert_eq!(Book::load(&path), Book::default());
    // Only so many are kept.
    let mut many = Book { volumes: (0..40).map(|i| (format!("{i:010}"), Kept { seen: i, ..Default::default() })).collect() };
    many.save(&path).unwrap();
    assert!(many.volumes.len() == 32 && many.volumes.contains_key("0000000039") && !many.volumes.contains_key("0000000000"));
}

#[test]
fn only_a_real_difference_is_written() {
    let mut a = Book::default();
    a.volumes.insert("k".into(), first());
    let mut b = a.clone();
    b.volumes.get_mut("k").unwrap().seen = 999;
    b.volumes.get_mut("k").unwrap().cursor = Some("s=1".into());
    assert!(!b.differs(&a));
    b.volumes.get_mut("k").unwrap().total = 1;
    assert!(b.differs(&a) && a.differs(&Book::default()));
}
