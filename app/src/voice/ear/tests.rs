use super::*;
use crate::voice::motion::Plan;
use egui::{Rect, pos2, vec2};

fn reading(state: &str) -> Option<Reading> {
    Some(match state {
        "Locked" => Reading::Locked,
        "Tentative" => Reading::Tentative,
        "Drifting" => Reading::Drifting,
        "Paused" => Reading::Paused,
        _ => return None,
    })
}

/// A report as the listener logs it: place, index, letter of how many, state, and the plan's evidence (word, letter), if
/// any (its letter's end as the listener puts it, the word's letters spread over 0.95 of it).
fn report((s, a, w): Loc, word: u32, (letter, letters): (u16, u16), state: &str, ev: Option<(u32, u16)>) -> Heard {
    let plan = ev.map(|ev| {
        let end = ev.0 as f32 + 0.95 * f32::from(ev.1 + 1) / f32::from(letters);
        Plan { seq: 1, age: 0.0, ev, ev_end: Some(end), now: end - 0.05, knots: Vec::new(), hold: None }
    });
    Heard { loc: (s, a, w), word, letter, letters, state: state.into(), conf: 1.0, speed: 5.0, t: 0.0, slid: None, alts: Vec::new(), plan }
}

type Report = (Loc, u32, (u16, u16), &'static str, Option<(u32, u16)>);

/// A Locked report whose plan's evidence is where it is.
fn at(loc: Loc, word: u32, letter: (u16, u16)) -> Report {
    (loc, word, letter, "Locked", Some((word, letter.0)))
}

/// The word heard for sure after each report.
fn replay(ear: &mut Ear, reports: &[Report]) -> Vec<Option<u32>> {
    reports
        .iter()
        .map(|&(loc, word, letter, state, ev)| {
            ear.heard(&report(loc, word, letter, state, ev), reading(state));
            ear.index()
        })
        .collect()
}

/// What the ear takes in at a moment (the clock's time is the audio's here).
#[derive(Clone, Copy)]
enum Step {
    /// A report, its evidence that moment's.
    Heard(Report),
    /// The voice came back (true) or went, its last loud level then.
    Voice(bool, f32),
    /// A frame, with nothing else.
    Frame,
}

/// The word heard for sure after each step, at its time (each step ends with a frame).
fn replay_at(ear: &mut Ear, steps: &[(f64, Step)]) -> Vec<Option<u32>> {
    steps
        .iter()
        .map(|&(now, step)| {
            match step {
                Step::Heard((loc, word, letter, state, ev)) => ear.heard(&Heard { t: now as f32, ..report(loc, word, letter, state, ev) }, reading(state)),
                Step::Voice(present, loud) => ear.voice(present, Some(loud), now),
                Step::Frame => {}
            }
            ear.tick(now);
            ear.index()
        })
        .collect()
}

#[test]
fn ab067basm_a_word_only_begun_is_never_heard_and_a_step_back_takes_the_word_heard_back() {
    // 64.96-68.48 s of ab067basm: the learner re-reads 67:8:9-10, the listener Locked on 8:11's first letters (64.96,
    // 65.28) before it was recited (68.36), back on 8:10 (66.24), then on with it. 8:10 (72544) is heard once the
    // reading is on 8:11 (its last letter alone, the voice going on, is not enough), 8:11 once it is on 8:12 (69.12),
    // and 8:10 goes back to 8:9 at the step back (nothing ahead kept through it).
    let reports: [Report; 19] = [
        at((67, 8, 9), 72543, (1, 5)),
        at((67, 8, 9), 72543, (2, 5)),
        at((67, 8, 9), 72543, (3, 5)),
        at((67, 8, 10), 72544, (0, 6)),
        at((67, 8, 10), 72544, (1, 6)),
        at((67, 8, 10), 72544, (3, 6)),
        at((67, 8, 10), 72544, (4, 6)),
        at((67, 8, 10), 72544, (5, 6)),
        at((67, 8, 11), 72545, (0, 3)),
        at((67, 8, 11), 72545, (1, 3)),
        ((67, 8, 11), 72545, (2, 3), "Tentative", None),
        at((67, 8, 10), 72544, (1, 6)),
        at((67, 8, 10), 72544, (3, 6)),
        at((67, 8, 10), 72544, (4, 6)),
        at((67, 8, 10), 72544, (5, 6)),
        at((67, 8, 11), 72545, (0, 3)),
        at((67, 8, 11), 72545, (1, 3)),
        at((67, 8, 12), 72546, (0, 5)),
        at((67, 8, 12), 72546, (2, 5)),
    ];
    let mut ear = Ear::default();
    let heard = replay(&mut ear, &reports);
    let (a, b, c) = (Some(72543), Some(72544), Some(72545));
    assert_eq!(heard, [None, None, None, a, a, a, a, a, b, b, b, a, a, a, a, b, b, c, c]);
    assert_eq!(ear.behind(), 2, "back over 8:9-10, read again in a row up to 8:11 (the run restarted within the word heard's)");
}

#[test]
fn a_word_is_heard_once_the_next_word_is_begun_or_the_reader_stops_after_its_last_letter() {
    // Its last letter on two reports, the voice going on (a letter held): not yet; the next word begun: heard.
    let held = [at((2, 7, 3), 102, (1, 4)), at((2, 7, 4), 103, (1, 4)), at((2, 7, 4), 103, (3, 4)), at((2, 7, 4), 103, (3, 4)), at((2, 7, 5), 104, (0, 4))];
    assert_eq!(replay(&mut Ear::default(), &held), [None, Some(102), Some(102), Some(102), Some(103)]);
    // An ayah's last word (2:7:4 its last letter at 10.0 s): heard once the voice has been gone 0.2 s (it went at 10.3,
    // its last loud level 10.1), not before; the frame asked for then.
    let mut ear = Ear::default();
    let end = [
        (9.4, Step::Heard(at((2, 7, 3), 102, (1, 4)))),
        (9.7, Step::Heard(at((2, 7, 4), 103, (1, 4)))),
        (10.0, Step::Heard(at((2, 7, 4), 103, (3, 4)))),
        (10.3, Step::Voice(false, 10.1)),
        (10.4, Step::Frame),
        (10.42, Step::Heard(((2, 7, 4), 103, (3, 4), "Paused", None))),
        (10.55, Step::Frame),
    ];
    assert_eq!(replay_at(&mut ear, &end[..5]), [None, Some(102), Some(102), Some(102), Some(102)]);
    assert!(ear.due(10.4).is_some_and(|s| (s - 0.1).abs() < 1e-4), "{:?}", ear.due(10.4));
    assert_eq!(replay_at(&mut ear, &end[5..]), [Some(102), Some(103)]);
    assert_eq!((ear.behind(), ear.due(10.55)), (1, None));
    // The voice back within 0.2 s (a stop consonant, a breath): still waiting; gone again for 0.2 s: heard.
    let mut ear = Ear::default();
    replay_at(&mut ear, &end[..3]);
    let blip = [(10.3, Step::Voice(false, 10.1)), (10.45, Step::Voice(true, 10.45)), (10.55, Step::Frame), (11.0, Step::Voice(false, 10.8)), (11.25, Step::Frame)];
    assert_eq!(replay_at(&mut ear, &blip), [Some(102), Some(102), Some(102), Some(102), Some(103)]);
    // Its last letter evidenced in the silence (the listener running on, 10.6 > 10.1 + 0.1): never voiced, not heard.
    let mut ear = Ear::default();
    replay_at(&mut ear, &end[..2]);
    let late = [(10.3, Step::Voice(false, 10.1)), (10.6, Step::Heard(at((2, 7, 4), 103, (3, 4)))), (10.9, Step::Frame)];
    assert_eq!(replay_at(&mut ear, &late), [Some(102), Some(102), Some(102)]);
    // A listener that does not say where the evidenced letter ends: no last letter heard, nothing at the stop.
    let mut ear = Ear::default();
    replay_at(&mut ear, &end[..2]);
    let mut h = Heard { t: 10.0, ..report((2, 7, 4), 103, (3, 4), "Locked", Some((103, 3))) };
    h.plan.as_mut().unwrap().ev_end = None;
    ear.heard(&h, Some(Reading::Locked));
    assert_eq!(replay_at(&mut ear, &end[3..5]), [Some(102), Some(102)]);
    ear.tick(11.0);
    assert_eq!(ear.index(), Some(102));
    // A Locked report back from the last letter (the listener taking it back), or one on another word: the wait ends.
    for then in [at((2, 7, 4), 103, (2, 4)), ((2, 7, 5), 104, (0, 4), "Tentative", None)] {
        let mut ear = Ear::default();
        replay_at(&mut ear, &end[..3]);
        let steps = [(10.1, Step::Heard(then)), (10.3, Step::Voice(false, 10.2)), (10.6, Step::Frame)];
        assert_eq!(replay_at(&mut ear, &steps), [Some(102); 3], "{then:?}");
    }
    // A word's last letter with no report on the word before it in its run (heard after a jump): not at the stop.
    let mut ear = Ear::default();
    let alone = [(9.7, Step::Heard(at((2, 7, 4), 103, (1, 4)))), (10.0, Step::Heard(at((2, 7, 4), 103, (3, 4)))), (10.3, Step::Voice(false, 10.1)), (10.6, Step::Frame)];
    assert_eq!(replay_at(&mut ear, &alone), [None; 4]);
    // A display lead (the report a word on from its evidence): the evidence counts.
    let mut ear = Ear::default();
    let led = [((2, 7, 4), 103, (1, 4), "Locked", Some((102, 1))), ((2, 7, 4), 103, (0, 4), "Locked", Some((103, 0)))];
    assert_eq!(replay(&mut ear, &led), [None, Some(102)]);
    // Reports with no plan (the listener running on into the next ayah in a breath), or unsure: nothing.
    let mut ear = Ear::default();
    let planless = [((2, 7, 4), 103, (1, 4), "Locked", None), ((2, 7, 5), 104, (0, 4), "Locked", None), ((2, 7, 6), 105, (0, 4), "Tentative", Some((105, 0)))];
    assert_eq!(replay(&mut ear, &planless), [None, None, None]);
}

#[test]
fn ab001fatiha_a_next_surahs_first_word_heard_in_a_held_madd_is_never_lit() {
    // 55.36-61 s of ab001fatiha (the app's 57.98 and 58.62 s): Abdal holds the madd of 1:7:9 ad-dallin (53.96-59.80);
    // the listener Locks on 2:1:1 alif-lam-mim at letters 1 and 2 of 3 (its last), then the voice goes (59.52, its last
    // loud level 59.32), and only then is it back on 1:7:9. 2:1:1 (29), in another surah, starts a run of its own: no
    // word before it was heard in its run, so the stop does not make it recited.
    let steps = [
        (55.36, Step::Heard(at((1, 7, 8), 27, (4, 6)))),
        (56.0, Step::Heard(at((1, 7, 9), 28, (0, 7)))),
        (56.32, Step::Heard(at((1, 7, 9), 28, (2, 7)))),
        (56.64, Step::Heard(((1, 7, 9), 28, (2, 7), "Drifting", None))),
        (57.92, Step::Heard(at((2, 1, 1), 29, (1, 3)))),
        (58.56, Step::Heard(at((2, 1, 1), 29, (2, 3)))),
        (59.52, Step::Voice(false, 59.32)),
        (59.72, Step::Frame),
        (60.0, Step::Frame),
        (60.16, Step::Heard(at((1, 7, 9), 28, (6, 7)))),
        (60.8, Step::Heard(((1, 7, 9), 28, (6, 7), "Paused", None))),
        (61.0, Step::Frame),
    ];
    let heard = replay_at(&mut Ear::default(), &steps);
    let a = Some(27);
    assert_eq!(heard, [None, a, a, a, None, None, None, None, None, None, None, None], "2:1:1 never; 1:7:8 forgotten in the other surah");
}

#[test]
fn wd036alike_a_misheard_last_letter_with_the_voice_going_on_is_never_lit() {
    // 85.76-89.28 s of wd036alike (the app's 86.78-89.02 s): 36:47:10 kafaru heard, then Wadee re-reads 47:8-10 "qala
    // alladhina kafaru"; the listener takes "alladhina" for 47:11 "lilladhina" (letters 1, 1, 3, 4 of 5: its last),
    // then is back on 47:10. The voice goes on (a gap under 0.2 s between the words): 47:11 (57077) is never heard.
    let steps = [
        (85.76, Step::Heard(at((36, 47, 9), 57075, (2, 4)))),
        (86.08, Step::Heard(at((36, 47, 10), 57076, (2, 4)))),
        (86.72, Step::Heard(at((36, 47, 10), 57076, (3, 4)))),
        (87.68, Step::Heard(at((36, 47, 11), 57077, (1, 5)))),
        (88.0, Step::Heard(at((36, 47, 11), 57077, (1, 5)))),
        (88.32, Step::Heard(at((36, 47, 11), 57077, (3, 5)))),
        (88.64, Step::Heard(at((36, 47, 11), 57077, (4, 5)))),
        (88.78, Step::Voice(false, 88.75)),
        (88.86, Step::Voice(true, 88.86)),
        (88.96, Step::Heard(at((36, 47, 10), 57076, (1, 4)))),
        (89.28, Step::Heard(at((36, 47, 10), 57076, (2, 4)))),
        (89.8, Step::Voice(false, 89.6)),
        (90.2, Step::Frame),
    ];
    let heard = replay_at(&mut Ear::default(), &steps);
    let (a, b) = (Some(57075), Some(57076));
    assert_eq!(heard, [None, a, a, b, b, b, b, b, b, a, a, a, a]);
}

#[test]
fn reach_keeps_its_run_across_an_outlier_and_a_step_back() {
    // 99-100 read, a wrong Locked report on 110 (no further words, at its last letter or not), then 101 on: no blank, and
    // the words reach back to 99 (one stretch read in a row).
    for outlier in [(0, 4), (3, 4)] {
        let mut ear = Ear::default();
        replay(&mut ear, &[at((2, 7, 1), 99, (1, 4)), at((2, 7, 2), 100, (1, 4)), at((2, 7, 3), 101, (1, 4))]);
        assert_eq!((ear.index(), ear.behind()), (Some(100), 1));
        let heard = replay(&mut ear, &[at((2, 7, 12), 110, outlier), at((2, 7, 3), 101, (1, 4)), at((2, 7, 4), 102, (1, 4)), at((2, 7, 5), 103, (0, 4))]);
        assert_eq!(heard, [Some(100), Some(100), Some(101), Some(102)], "{outlier:?}");
        assert_eq!(ear.behind(), 3, "{outlier:?}");
    }
    // A run begun two words on from the word heard (a word dropped): its own reach.
    let mut ear = Ear::default();
    replay(&mut ear, &[at((2, 7, 1), 99, (1, 4)), at((2, 7, 2), 100, (1, 4)), at((2, 7, 4), 102, (1, 4)), at((2, 7, 5), 103, (1, 4))]);
    assert_eq!((ear.index(), ear.behind()), (Some(102), 0));
}

#[test]
fn a_word_dropped_is_never_heard_and_the_word_heard_reaches_back_only_over_its_run() {
    // 2:7:1 heard (2:7:2 only to its last letter); the reading heard next on 2:7:4 (2:7:3 dropped, or the listener
    // guessing ahead): 2:7:3 never.
    let mut ear = Ear::default();
    let reports = [
        at((2, 7, 1), 100, (1, 4)),
        at((2, 7, 2), 101, (1, 4)),
        at((2, 7, 2), 101, (3, 4)),
        at((2, 7, 4), 103, (0, 4)),
        at((2, 7, 4), 103, (2, 4)),
        at((2, 7, 4), 103, (3, 4)),
        at((2, 7, 5), 104, (0, 4)),
        at((2, 7, 6), 105, (1, 4)),
    ];
    let mut behind = Vec::new();
    for r in reports {
        replay(&mut ear, &[r]);
        behind.push((ear.index(), ear.behind()));
    }
    let (a, c, d) = (Some(100), Some(103), Some(104));
    assert_eq!(behind, [(None, 0), (a, 0), (a, 0), (a, 0), (a, 0), (a, 0), (c, 0), (d, 1)]);
}

#[test]
fn a036fwd_the_listener_running_on_into_an_ayah_never_recited_is_not_heard() {
    // 36:5's end (its last word heard at the pause), two Locked reports on 36:6:1 (the first with no plan, the second on
    // its first letter), then the reader is heard at 36:30 (a far jump: 36:6 was never recited).
    let steps = [
        (8.0, Step::Heard(at((36, 5, 2), 56685, (4, 6)))),
        (8.32, Step::Heard(at((36, 5, 3), 56686, (2, 6)))),
        (8.64, Step::Heard(at((36, 5, 3), 56686, (5, 6)))),
        (8.9, Step::Voice(false, 8.7)),
        (8.96, Step::Heard(((36, 5, 3), 56686, (5, 6), "Paused", None))),
        (9.15, Step::Frame),
        (9.6, Step::Heard(((36, 6, 1), 56687, (5, 6), "Locked", None))),
        (9.92, Step::Heard(at((36, 6, 1), 56687, (0, 6)))),
        (10.24, Step::Heard(((36, 6, 1), 56687, (0, 6), "Tentative", None))),
        (12.0, Step::Voice(true, 12.0)),
        (12.32, Step::Heard(at((36, 30, 1), 56908, (5, 6)))),
        (12.64, Step::Heard(at((36, 30, 2), 56909, (0, 6)))),
        (12.96, Step::Heard(at((36, 30, 3), 56910, (2, 6)))),
    ];
    let heard = replay_at(&mut Ear::default(), &steps);
    let (a, b) = (Some(56685), Some(56686));
    assert_eq!(heard, [None, a, a, a, a, b, b, b, b, b, None, Some(56908), Some(56909)]);
}

#[test]
fn a036back_planless_reports_at_an_ayahs_start_wait_for_its_evidence() {
    // 36:23:15 still sounding while two planless Locked reports say 36:24:1 (0.63 s early in round 2).
    let reports: [Report; 8] = [
        at((36, 23, 15), 56863, (0, 5)),
        at((36, 23, 15), 56863, (1, 5)),
        ((36, 24, 1), 56864, (2, 4), "Locked", None),
        ((36, 24, 1), 56864, (2, 4), "Locked", None),
        ((36, 24, 1), 56864, (2, 4), "Paused", None),
        at((36, 24, 1), 56864, (0, 4)),
        at((36, 24, 1), 56864, (1, 4)),
        at((36, 24, 1), 56864, (2, 4)),
    ];
    let heard = replay(&mut Ear::default(), &reports);
    let a = Some(56863);
    assert_eq!(heard, [None, None, None, None, None, a, a, a]);
}

#[test]
fn a036back_re_reading_from_mid_ayah_forgets_the_word_heard_then_goes_on_afresh() {
    // 36:23 read to its 13th word, then again from its 6th: the word heard is forgotten at the step back (further back
    // than a word or two), and goes on from there (36:23:7 once 36:23:8 is begun, not at its last letter).
    let reports: [Report; 8] = [
        at((36, 23, 12), 56860, (5, 6)),
        at((36, 23, 13), 56861, (0, 6)),
        at((36, 23, 13), 56861, (3, 6)),
        at((36, 23, 6), 56854, (3, 6)),
        at((36, 23, 7), 56855, (3, 6)),
        at((36, 23, 7), 56855, (5, 6)),
        at((36, 23, 8), 56856, (0, 6)),
        at((36, 23, 8), 56856, (2, 6)),
    ];
    let heard = replay(&mut Ear::default(), &reports);
    let (a, b, c) = (Some(56860), Some(56854), Some(56855));
    assert_eq!(heard, [None, a, a, None, b, b, c, c]);
}

#[test]
fn a056rep_a_repeat_from_an_earlier_ayah_is_heard_afresh() {
    // 56:6:3 being read, a pause, then the reader repeats from 56:4:1 (the first report back has no plan).
    let reports: [Report; 8] = [
        at((56, 6, 2), 68905, (4, 6)),
        at((56, 6, 3), 68906, (0, 6)),
        at((56, 6, 3), 68906, (3, 6)),
        ((56, 6, 3), 68906, (3, 6), "Paused", None),
        ((56, 4, 1), 68897, (0, 6), "Locked", None),
        at((56, 4, 1), 68897, (2, 6)),
        at((56, 4, 2), 68898, (0, 6)),
        at((56, 4, 2), 68898, (2, 6)),
    ];
    let heard = replay(&mut Ear::default(), &reports);
    let a = Some(68905);
    assert_eq!(heard, [None, a, a, a, None, None, Some(68897), Some(68897)]);
}

#[test]
fn a_step_back_takes_the_word_heard_back_within_its_run_and_never_ahead_of_it() {
    let read = [at((2, 7, 1), 100, (2, 4)), at((2, 7, 2), 101, (1, 4)), at((2, 7, 3), 102, (1, 4)), at((2, 7, 4), 103, (1, 4)), at((2, 7, 5), 104, (0, 4))];
    let mut ear = Ear::default();
    assert_eq!(replay(&mut ear, &read).last(), Some(&Some(103)));
    // Two words back (102): 101, the word before it; then on again as the reading goes on, reaching back over the
    // words read in a row before the step back (100 on).
    let back = [at((2, 7, 3), 102, (1, 4)), at((2, 7, 3), 102, (3, 4)), at((2, 7, 4), 103, (0, 4))];
    assert_eq!(replay(&mut ear, &back), [Some(101), Some(101), Some(102)]);
    assert_eq!(ear.behind(), 2);
    // Back to its run's first word: nothing finished in the run (100 was its first), forgotten.
    let mut ear = Ear::default();
    replay(&mut ear, &read[..3]);
    assert_eq!(ear.index(), Some(101));
    assert_eq!(replay(&mut ear, &[at((2, 7, 1), 100, (2, 4))]), [None]);
    // A letter back in a word (from its last letter) is no step back.
    let mut ear = Ear::default();
    let letter_back = [at((2, 7, 3), 102, (1, 4)), at((2, 7, 4), 103, (1, 4)), at((2, 7, 4), 103, (3, 4)), at((2, 7, 4), 103, (2, 4))];
    assert_eq!(replay(&mut ear, &letter_back), [None, Some(102), Some(102), Some(102)]);
}

#[test]
fn unsure_reports_far_ahead_lost_another_surah_or_a_basmala_forget_it() {
    let sure = [at((2, 7, 3), 102, (1, 4)), at((2, 7, 4), 103, (1, 4))];
    // Unsure back further: kept (the light waits for the dot to come back to it).
    let mut ear = Ear::default();
    replay(&mut ear, &sure);
    replay(&mut ear, &[((2, 6, 1), 90, (1, 4), "Tentative", None)]);
    assert_eq!(ear.index(), Some(102));
    for gone in [((2, 9, 1), 130, (1, 4), "Drifting", None), ((2, 7, 4), 103, (1, 4), "Searching", None), ((3, 1, 1), 104, (0, 4), "Tentative", None), ((3, 0, 1), 104, (0, 4), "Locked", None)] {
        let mut ear = Ear::default();
        replay(&mut ear, &sure);
        replay(&mut ear, &[gone]);
        assert_eq!(ear.index(), None, "{gone:?}");
    }
}

/// One line: 1:7's last two words, then 2's basmala (four words, no ayah's) and 2:1, 2:2 (a page as it is laid out).
fn surah_start() -> Vec<Slot> {
    let at = |k: f32, loc: Loc| (loc, Rect::from_min_size(pos2(500.0 - 50.0 * k, 0.0), vec2(40.0, 40.0)), 28.0, 20.0);
    let locs = [(1, 7, 8), (1, 7, 9), (2, 0, 1), (2, 0, 2), (2, 0, 3), (2, 0, 4), (2, 1, 1), (2, 2, 1)];
    locs.iter().enumerate().map(|(k, &l)| at(k as f32, l)).collect()
}

#[test]
fn the_word_heard_is_found_counting_only_the_ayahs_words() {
    let words = surah_start();
    // Heard by reports at 2:2:1 (index 30): 2:1:1 (29) and 1:7:9 (28) are 1 and 2 back, the basmala's slots between not
    // counted.
    let ear = |at: Loc, index: u32, word: u32| Ear { heard: Some(Word { at, index, word, from: word }), count: 1, ..Ear::default() };
    assert_eq!(ear((2, 2, 1), 30, 30).word(&words).map(|j| words[j].0), Some((2, 2, 1)));
    assert_eq!(ear((2, 2, 1), 30, 29).word(&words).map(|j| words[j].0), Some((2, 1, 1)));
    assert_eq!(ear((2, 2, 1), 30, 28).word(&words).map(|j| words[j].0), Some((1, 7, 9)));
    assert_eq!(ear((2, 1, 1), 29, 27).word(&words).map(|j| words[j].0), Some((1, 7, 8)));
    // Off screen: none.
    assert_eq!(ear((2, 1, 1), 29, 26).word(&words), None);
    assert_eq!(ear((2, 3, 1), 31, 31).word(&words), None);
}
