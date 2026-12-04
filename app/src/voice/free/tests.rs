use egui::{pos2, vec2};

use super::*;

const AT: (Loc, u32) = ((2, 255, 3), 300);

/// A report of `word` at `loc` in `state` at `now`, through the gate as the app takes it in: whether the reader read on
/// from a view of theirs.
fn hear(f: &mut Free, word: u32, loc: Loc, state: &str, now: f64) -> bool {
    let h = Heard { loc, word, letter: 0, letters: 4, state: state.into(), conf: 0.97, speed: 8.2, t: 0.0, slid: None, alts: Vec::new(), plan: None };
    f.gate(h, now).iter().filter(|h| f.heard(h.word, h.loc, &h.state, now)).count() > 0
}

/// Read up to word 300 (2:255:3), reported at `t`, the voice present until `t` + 0.5, then absent.
fn read(t: f64) -> Free {
    let mut f = Free::default();
    f.voice(true, t - 1.0);
    hear(&mut f, 299, (2, 255, 2), "Locked", t - 0.4);
    hear(&mut f, 300, AT.0, "Locked", t);
    f.voice(false, t + 0.5);
    f
}

/// A view of 2:255 from word `from` on, each word 40 tall in a 300 × 400 area, the first at `top`.
fn view(from: u16, top: f32) -> (Vec<Slot>, Rect) {
    let words = (from..from + 10).map(|w| ((2, 255, w), Rect::from_min_size(pos2(100.0, top + 40.0 * f32::from(w - from)), vec2(50.0, 40.0)), 0.0, 20.0)).collect();
    (words, Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 400.0)))
}

#[test]
fn a_move_in_a_silence_is_the_readers_and_a_move_while_reading_is_not() {
    let mut f = read(10.0);
    // (A breath, or a stop inside the recitation, is no silence.)
    assert!(!f.silent(12.4, true) && f.silent(12.5, true));
    f.moved(12.5);
    assert!(f.holds());
    let (words, area) = view(40, 0.0);
    f.note(&words, area, 20.0);
    assert_eq!(f.note(&words, area, 21.5).0, Some(AT.0));
    // The voice present and reading on: not silent.
    let mut f = read(10.0);
    f.voice(true, 10.8);
    hear(&mut f, 301, (2, 255, 4), "Locked", 10.9);
    assert!(!f.silent(11.0, true));
    // A stalled microphone is silent, however recent the words.
    assert!(f.silent(11.0, false));
}

#[test]
fn a_move_with_the_voice_absent_a_moment_is_the_readers_once_that_is_a_silence_and_not_if_it_was_a_breath() {
    let mut f = read(10.0);
    f.touched(11.0, true);
    assert!(!f.holds());
    assert_eq!(f.tick(11.5, true), Some(1.0));
    assert_eq!(f.tick(12.5, true), None);
    assert!(f.holds());
    // The voice back first: a breath, and the move one while reading.
    let mut f = read(10.0);
    f.touched(11.0, true);
    f.voice(true, 11.5);
    f.voice(false, 12.0);
    assert!(f.tick(15.0, true).is_none() && !f.holds());
    // A move with the voice present stays one while reading.
    let mut f = read(10.0);
    f.voice(true, 10.8);
    f.touched(11.0, true);
    f.voice(false, 11.2);
    assert!(f.tick(15.0, true).is_none() && !f.holds());
}

#[test]
fn reading_on_ends_it_and_a_report_in_the_pause_does_not() {
    let mut f = read(10.0);
    f.moved(10.6);
    // The listener's next word while the levels say silent (a breath heard as it), or the same word again.
    assert!(!hear(&mut f, 301, (2, 255, 4), "Locked", 11.0));
    f.voice(true, 11.1);
    assert!(!hear(&mut f, 301, (2, 255, 4), "Drifting", 11.2), "the word last heard again");
    assert!(!hear(&mut f, 300, AT.0, "Locked", 11.3) && f.holds());
    // Right after the place left, or far from it (a look back, read there).
    assert!(hear(&mut f, 302, (2, 255, 5), "Locked", 11.5) && !f.holds());
    for (word, loc, state) in [(250, (2, 254, 9), "Locked"), (307, (2, 255, 10), "Drifting")] {
        let mut f = read(10.0);
        f.moved(10.6);
        f.voice(true, 11.0);
        assert!(hear(&mut f, word, loc, state, 11.2) && !f.holds());
    }
}

#[test]
fn a_repeat_of_the_word_drifted_to_or_a_drift_without_levels_does_not_end_it() {
    // Drifted on in the pause, then a cough: the word drifted to again.
    let mut f = read(10.0);
    f.moved(10.6);
    hear(&mut f, 301, (2, 255, 4), "Drifting", 11.0);
    hear(&mut f, 302, (2, 255, 5), "Drifting", 11.5);
    f.voice(true, 12.0);
    assert!(!hear(&mut f, 302, (2, 255, 5), "Drifting", 12.1) && f.holds());
    // A search in the pause is no drift: a word before the one searched, heard with the voice back, is reading on.
    let mut f = read(10.0);
    f.moved(10.6);
    hear(&mut f, 310, (2, 255, 13), "Searching", 11.0);
    f.voice(true, 12.0);
    assert!(hear(&mut f, 305, (2, 255, 8), "Drifting", 12.1));
    // A listener that sends no levels: a Drifting word is no reading on, a Locked one is.
    let mut f = Free::default();
    hear(&mut f, 300, AT.0, "Locked", 10.0);
    hear(&mut f, 300, AT.0, "Paused", 12.0);
    f.moved(12.7);
    assert!(f.holds());
    assert!(!hear(&mut f, 301, (2, 255, 4), "Drifting", 14.0));
    assert!(hear(&mut f, 302, (2, 255, 5), "Locked", 14.5));
}

#[test]
fn the_place_last_read_is_a_word_read_not_one_drifted_to_in_the_pause() {
    let mut f = read(10.0);
    // In the pause the listener drifts on, even sure of a word: none of it was read.
    hear(&mut f, 301, (2, 255, 4), "Drifting", 10.5);
    hear(&mut f, 303, (2, 255, 6), "Locked", 11.0);
    hear(&mut f, 303, (2, 255, 6), "Paused", 11.4);
    f.moved(11.5);
    let (words, area) = view(40, 0.0);
    f.note(&words, area, 12.0);
    assert_eq!(f.note(&words, area, 13.5).0, Some(AT.0));
    // With no levels, a Locked word is read, a Drifting one is not.
    let mut f = Free::default();
    hear(&mut f, 300, AT.0, "Locked", 10.0);
    hear(&mut f, 301, (2, 255, 4), "Drifting", 10.5);
    f.moved(11.0);
    f.note(&words, area, 12.0);
    assert_eq!(f.note(&words, area, 13.5).0, Some(AT.0));
}

#[test]
fn the_place_last_read_is_borne_out_by_the_voice_going_on_or_the_next_word() {
    // As Idris Abkar's 56:6 to its end (56:6:3 held 3.4 s): the listener takes 56:7:1 1.5 s before the recitation
    // stops there, sure of it, the voice on until then. Before, the toast offered 56:7.
    let mut f = Free::default();
    f.voice(true, 20.0);
    hear(&mut f, 5005, (56, 6, 2), "Locked", 22.72);
    hear(&mut f, 5006, (56, 6, 3), "Locked", 25.28);
    hear(&mut f, 5006, (56, 6, 3), "Paused", 26.56);
    hear(&mut f, 5006, (56, 6, 3), "Locked", 26.88);
    hear(&mut f, 5007, (56, 7, 1), "Locked", 27.52);
    f.voice(false, 29.25);
    hear(&mut f, 5007, (56, 7, 1), "Paused", 29.44);
    assert!(!f.silent(31.2, true) && f.silent(31.3, true));
    f.moved(31.3);
    let (words, area) = view(40, 0.0);
    f.note(&words, area, 31.3);
    assert_eq!(f.note(&words, area, 33.0).0, Some((56, 6, 3)));
    // Its next word heard, an ayah's first word is read.
    let mut f = Free::default();
    f.voice(true, 20.0);
    hear(&mut f, 5006, (56, 6, 3), "Locked", 25.28);
    hear(&mut f, 5007, (56, 7, 1), "Locked", 27.52);
    hear(&mut f, 5008, (56, 7, 2), "Locked", 28.2);
    f.voice(false, 28.3);
    f.moved(30.5);
    f.note(&words, area, 30.5);
    assert_eq!(f.note(&words, area, 32.0).0, Some((56, 7, 1)));
    // A word the voice stops right after (a breath taken as it) is not read, nor, with no levels, one reported a moment
    // ago.
    let mut f = read(10.0);
    f.voice(true, 10.6);
    hear(&mut f, 301, (2, 255, 4), "Locked", 10.7);
    f.voice(false, 10.8);
    f.moved(13.0);
    f.note(&words, area, 13.0);
    assert_eq!(f.note(&words, area, 14.5).0, Some(AT.0));
    let mut f = Free::default();
    hear(&mut f, 300, AT.0, "Locked", 10.0);
    hear(&mut f, 301, (2, 255, 4), "Locked", 12.0);
    f.moved(12.2);
    f.note(&words, area, 13.0);
    assert_eq!(f.note(&words, area, 14.5).0, Some(AT.0));
}

#[test]
fn a_word_is_read_by_the_voice_going_on_until_it_stops_not_until_the_levels_say_so() {
    let (words, area) = view(40, 0.0);
    let place = |f: &mut Free| {
        f.moved(14.0);
        f.note(&words, area, 14.0);
        f.note(&words, area, 15.5).0
    };
    // The levels say absent 0.45 s after 2:255:4 (the voice gone `CARRY` before that): not read. Before, it was.
    let mut f = read(10.0);
    f.voice(true, 10.8);
    hear(&mut f, 301, (2, 255, 4), "Locked", 11.0);
    f.voice(false, 11.45);
    assert_eq!(place(&mut f), Some(AT.0));
    // A breath right after it, and the voice back on it for 0.5 s: read. Before, only once the next word was heard.
    let mut f = read(10.0);
    f.voice(true, 10.8);
    hear(&mut f, 301, (2, 255, 4), "Locked", 11.0);
    f.voice(false, 11.1);
    f.voice(true, 11.5);
    f.voice(false, 12.2);
    assert_eq!(place(&mut f), Some((2, 255, 4)));
}

#[test]
fn levels_that_say_the_voice_is_present_keep_a_long_word_from_being_silent_until_they_go_stale() {
    // A long madd: no new word for 4 s, the levels present (the listener's reports come on).
    let mut f = Free::default();
    f.voice(true, 9.0);
    hear(&mut f, 300, AT.0, "Locked", 10.0);
    for k in 1..=12 {
        hear(&mut f, 300, AT.0, "Locked", 10.0 + 0.32 * f64::from(k));
    }
    assert!(!f.silent(14.0, true));
    // The listener's news stopped (a recording ended): stale, and nothing read on, silent.
    assert!(!f.silent(15.8, true) && f.silent(16.4, true));
    // Without levels, no new word for 2.5 s is silent, however the reports come.
    let mut f = Free::default();
    hear(&mut f, 300, AT.0, "Locked", 10.0);
    hear(&mut f, 300, AT.0, "Locked", 12.4);
    assert!(!f.silent(12.4, true) && f.silent(12.5, true));
    hear(&mut f, 300, AT.0, "Paused", 12.6);
    assert!(f.silent(12.7, true), "the same word again is not reading on");
    f.moved(12.7);
    assert!(hear(&mut f, 301, (2, 255, 4), "Locked", 14.0) && !f.holds());
}

#[test]
fn a_view_that_begins_where_the_reading_goes_on_shows_no_toast() {
    let mut f = read(10.0);
    f.moved(10.6);
    // A page turned on: the view begins at the next word, or a few on.
    for from in [4, 9] {
        let (words, area) = view(from, 0.0);
        assert!((0..60).all(|k| f.note(&words, area, 11.0 + 0.1 * f64::from(k)) == (None, None)), "{from}");
    }
    // The place read in view, high or low.
    for top in [-20.0, 280.0] {
        let (words, area) = view(1, top);
        assert!((0..60).all(|k| f.note(&words, area, 20.0 + 0.1 * f64::from(k)) == (None, None)), "{top}");
    }
    // Further on, or before it: the toast.
    for from in [12, 280] {
        let mut f = read(10.0);
        f.moved(10.6);
        let (mut words, area) = view(from, 0.0);
        if from > 255 {
            words.iter_mut().for_each(|w| w.0 = (2, 250, w.0.2 - 270));
        }
        f.note(&words, area, 11.0);
        assert_eq!(f.note(&words, area, 12.5).0, Some(AT.0), "{from}");
    }
}

#[test]
fn words_on_counts_across_ayahs_and_surahs() {
    assert_eq!(words_on((2, 255, 3), (2, 255, 4), 8), Some(1));
    assert_eq!(words_on((2, 255, 3), (2, 255, 3), 8), None);
    assert_eq!(words_on((2, 255, 3), (2, 255, 1), 8), None);
    // 1:7 has nine words; al-Baqarah's first ayah one.
    assert_eq!(words_on((1, 7, 8), (2, 1, 1), 8), Some(2));
    assert_eq!(words_on((1, 7, 8), (2, 2, 1), 8), Some(3));
    assert_eq!(words_on((1, 1, 1), (2, 2, 1), 8), None);
    assert_eq!(words_on((114, 6, 3), (1, 1, 1), 8), None);
}

#[test]
fn the_toast_shows_after_the_place_is_out_of_view_for_a_moment() {
    let mut f = read(10.0);
    f.moved(10.6);
    let (away, area) = view(40, 0.0);
    let (here, _) = view(1, 0.0);
    assert_eq!(f.note(&here, area, 11.0), (None, None));
    assert_eq!(f.note(&away, area, 11.0), (None, Some(1.5)));
    assert_eq!(f.note(&away, area, 12.0).0, None);
    assert_eq!(f.note(&away, area, 12.5), (Some(AT.0), None));
    // Dismissed: gone until the place is in view again, or the reader moves the view again.
    f.dismiss();
    assert_eq!(f.note(&away, area, 13.0), (None, None));
    f.moved(13.0);
    assert_eq!(f.note(&away, area, 13.0).0, None);
    assert_eq!(f.note(&away, area, 14.5).0, Some(AT.0));
    f.dismiss();
    assert_eq!(f.note(&here, area, 15.0), (None, None));
    assert!(f.holds(), "in view, the view stays theirs");
    assert_eq!(f.note(&away, area, 16.0).0, None);
    assert_eq!(f.note(&away, area, 17.5).0, Some(AT.0));
    // Going back follows again; so does a listener joined anew.
    f.back();
    assert_eq!((f.holds(), f.note(&away, area, 20.0)), (false, (None, None)));
    f.moved(20.0);
    f.reset();
    assert!(!f.holds() && f.silent(30.0, true));
}
