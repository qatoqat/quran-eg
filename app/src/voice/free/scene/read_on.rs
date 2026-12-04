//! Reading on from a view the reader moved to in a silence: followed again as after any move of theirs.

use super::*;

/// Reads on from word `k` (the voice back), a word every 0.64 s, to `until`: the frames.
pub(super) fn read_on(s: &mut Scene, k: u16, until: f64) -> Vec<(f64, Shown)> {
    s.present(true);
    let mut frames = Vec::new();
    let mut j = 0;
    while s.t < until {
        s.say(k + j / 2, (j % 2) * 2, "Locked");
        j += 1;
        let next = s.t + 0.32;
        frames.extend(s.until(next));
    }
    frames
}

pub(super) fn sequence(frames: &[(f64, Shown)]) -> Vec<(f64, String)> {
    let mut seq: Vec<(f64, String)> = Vec::new();
    for (t, f) in frames {
        let line = f.texts.first().map(|x| x.0.clone()).unwrap_or_default();
        if seq.last().is_none_or(|l| l.1 != line) {
            seq.push((*t, line));
        }
    }
    seq
}

/// When the frames first said "Moving to `to`", and first took the reader somewhere (and where), `from` s on.
pub(super) fn counted(frames: &[(f64, Shown)], to: &str, from: f64) -> (Option<f64>, Option<(f64, WordRef)>) {
    let moving = frames.iter().find(|(_, f)| f.says(&format!("Moving to {to} "))).map(|f| f.0 - from);
    (moving, frames.iter().find_map(|(t, f)| Some((t - from, f.steer.go_to?))))
}

/// Silent from 4.2 s (2:3 read), the view scrolled down to `dy` at 4.5 s, the voice back at 6.5 s.
fn looked(dy: f32) -> Scene {
    let mut s = silence();
    s.frame(4.5 + FRAME, Some(dy), Vec::new());
    s.until(6.5);
    s
}

#[test]
fn reading_on_follows_again_scrolled_back_on_screen_and_counted_down_to_off_screen() {
    // In view, low (the lines read below three fifths down): scrolled back once the reader reads on.
    let mut s = looked(-150.0);
    // A report of the next word in the pause (a breath heard as it) is not reading on.
    s.say(10, 0, "Locked");
    s.until(7.5);
    assert_eq!(s.dy, -150.0);
    s.present(true);
    s.say(11, 0, "Locked");
    s.until(8.5);
    assert!(s.dy > -100.0, "scrolled back: {}", s.dy);
    // Out of view, right after the place left, sure of it or not at first (as Abdal's 36:5 after a stop): counted down
    // to, as after any move of theirs, never taken there at once nor "Sounds like".
    for conf in [0.97, 0.78] {
        let mut s = looked(300.0);
        s.present(true);
        s.say_as(10, 0, "Locked", conf);
        let mut frames = s.until(6.82);
        frames.extend(read_on(&mut s, 10, 14.0));
        let (moving, gone) = counted(&frames, "2:4", 6.5);
        assert!(moving.is_some_and(|t| t < 1.6) && gone.is_some_and(|(t, to)| t >= 4.0 && to.verse >= 4), "{moving:?} {gone:?}");
        assert!(frames.iter().all(|(_, f)| !f.says("Sounds like") && !f.says("Last read")) && !s.voice.free.holds());
    }
}

#[test]
fn reading_on_elsewhere_off_screen_is_counted_down_to() {
    // Back a little (an ayah read again), or far on.
    for (from, to) in [(4, "2:2"), (61, "2:21")] {
        let mut s = looked(300.0);
        let frames = read_on(&mut s, from, 14.0);
        let (moving, gone) = counted(&frames, to, 6.5);
        assert!(moving.is_some_and(|t| t < 2.5) && gone.is_some_and(|(t, _)| t >= 4.0), "{to}: {moving:?} {gone:?} {:?}", sequence(&frames));
        // (A jump far on is held until the reading goes on there: the place last read is offered until then.)
        assert!(frames.iter().all(|(t, f)| !f.says("Sounds like") && (*t < 8.0 || !f.says("Last read"))), "{to}: {:?}", sequence(&frames));
    }
}

#[test]
fn a_stale_drift_right_after_the_place_left_never_moves_the_view_and_reading_elsewhere_is_counted_down_to_there() {
    // As Kalbani's 56:6 then 56:38: in the silence the listener takes the next ayah's first and third words, sure of
    // them; the view stays. The voice back, its first report is that third word (stale), then the reader reads 2:30.
    let mut s = looked(300.0);
    for k in [10, 12] {
        s.say(k, 0, "Locked");
        let next = s.t + 0.64;
        assert!(s.until(next).iter().all(|(_, f)| f.steer == Steer::default() && !f.says("Moving")));
    }
    let frames = s.until(10.0);
    assert!(frames.iter().all(|(_, f)| f.steer == Steer::default()) && s.voice.free.holds() && s.dy == 300.0);
    s.present(true);
    s.say(12, 1, "Locked");
    let mut frames = s.until(10.3);
    frames.extend(read_on(&mut s, 88, 18.0));
    let (moving, gone) = counted(&frames, "2:30", 10.0);
    assert!(moving.is_some_and(|t| t < 2.0) && gone.is_some_and(|(t, to)| t >= 4.0 && to.verse >= 30), "{moving:?} {gone:?} {:?}", sequence(&frames));
    assert!(frames.iter().all(|(_, f)| !f.says("Sounds like") && f.steer.go_to.is_none_or(|to| to.verse >= 30)), "{:?}", sequence(&frames));
}

#[test]
fn a_stale_word_at_the_voices_return_then_reading_on_off_screen_is_counted_down_to_not_sounds_like() {
    // As with a long pause recorded: the voice comes back and the listener's first report is the next ayah's third word
    // (stale), then the reader reads that ayah from its start, off screen. Before, the stale word made the place a
    // look-alike ("Sounds like 2:4", waiting for the reader for good) and the view never came back.
    let mut s = looked(300.0);
    s.present(true);
    s.say(12, 0, "Locked");
    let mut frames = s.until(6.9);
    frames.extend(read_on(&mut s, 10, 15.5));
    let (moving, gone) = counted(&frames, "2:4", 6.5);
    assert!(moving.is_some_and(|t| t < 1.6) && gone.is_some_and(|(t, to)| t >= 4.0 && to.verse >= 4), "{moving:?} {gone:?} {:?}", sequence(&frames));
    assert!(frames.iter().all(|(_, f)| !f.says("Sounds like") && !f.says("Last read")) && !s.voice.free.holds());
}

#[test]
fn a_cough_on_the_word_drifted_to_or_a_drift_without_levels_leaves_the_view_as_it_is() {
    // In the pause the listener drifts on to 2:4:2; a cough, the voice heard, is that word again.
    let mut s = looked(300.0);
    s.say(10, 0, "Drifting");
    s.until(7.0);
    s.say(11, 0, "Drifting");
    s.until(7.5);
    s.present(true);
    s.say(11, 1, "Drifting");
    s.until(7.7);
    s.present(false);
    let frames = s.until(11.5);
    assert!(s.voice.free.holds() && s.dy == 300.0 && frames.iter().all(|(_, f)| f.steer == Steer::default()));
    assert!(frames.last().unwrap().1.says("Last read: 2:3"));
    // A listener that sends no levels: silent once nothing is read on for a while; a word drifted to is no reading on.
    let (link, news) = Link::fake();
    let colors = Colors::of(&quran_core::settings::Settings::default(), false);
    let mut s = Scene { voice: Voice::with(link, "", false), news, ctx: egui::Context::default(), settings: Settings::default(), colors, dy: 0.0, t: 0.0 };
    s.news.send(Event::Connected).unwrap();
    for (i, k) in [7, 7, 8, 8, 9, 9].into_iter().enumerate() {
        s.say(k, if i % 2 == 0 { 0 } else { 2 }, "Locked");
        s.until(0.3 + 0.32 * i as f64);
    }
    s.say(9, 3, "Paused");
    s.until(5.0);
    s.frame(5.0 + FRAME, Some(300.0), Vec::new());
    s.until(7.0);
    s.say(10, 0, "Drifting");
    let frames = s.until(10.0);
    assert!(s.voice.free.holds() && frames.iter().all(|(_, f)| f.steer == Steer::default()));
    assert!(frames.last().unwrap().1.says("Last read: 2:3"));
}

#[test]
fn scrolling_continuously_reading_on_in_the_line_left_brings_the_view_back() {
    // Stopped mid-line (2:3:2), the view put lower in the pause; reading on in that line.
    let mut settings = Settings::default();
    settings.motion.continuous_scroll = true;
    let mut s = Scene::read_to(8, "Paused", settings);
    s.present(false);
    s.until(4.5);
    s.frame(4.5 + FRAME, Some(-150.0), Vec::new());
    s.until(6.5);
    assert_eq!(s.dy, -150.0);
    s.present(true);
    for letter in 0..4 {
        s.say(9, letter, "Locked");
        let next = s.t + 0.32;
        s.until(next);
    }
    // Before, the view was left alone until the next line.
    assert!(s.dy > -110.0 && !s.voice.free.holds(), "{}", s.dy);
}

#[test]
fn a_word_drifted_to_in_the_silence_heard_as_the_voice_returns_is_no_reading_on_there() {
    // As Idris Abkar's 56:6 then 20 s of silence: the listener drifts on ten words in it (two of them passed over), sure
    // of the first; the voice back, it reports the word drifted to (sure), searches, the same word again, and then the
    // reading from the word after the place left. Before, the word drifted to was reading on elsewhere (a countdown
    // there; in the app, with the words passed over in the drift marked skipped).
    let mut s = looked(300.0);
    s.say(10, 0, "Locked");
    s.until(7.0);
    for k in [10, 11, 12, 13, 16, 17, 18, 19] {
        s.say(k, 2, "Drifting");
        let next = s.t + 0.5;
        s.until(next);
    }
    s.present(true);
    let mut frames = Vec::new();
    for (k, state) in [(19, "Locked"), (10, "Searching"), (19, "Locked")] {
        s.say(k, 0, state);
        let next = s.t + 0.32;
        frames.extend(s.until(next));
    }
    assert!(s.voice.free.holds());
    let from = s.t;
    frames.extend(read_on(&mut s, 10, from + 7.0));
    let (moving, gone) = counted(&frames, "2:4", from);
    assert!(moving.is_some_and(|t| t < 1.6) && gone.is_some_and(|(t, to)| t >= 4.0 && to.verse < 7), "{moving:?} {gone:?} {:?}", sequence(&frames));
    assert!(frames.iter().all(|(_, f)| !f.says("Moving to 2:7") && !f.says("Skipped") && !f.says("Sounds")), "{:?}", sequence(&frames));
}

#[test]
fn the_next_word_heard_in_the_silence_and_read_with_the_voice_back_is_reading_on() {
    // As a cough in a long stop: the listener takes the word after the place left in the silence, sure of it; the voice
    // back, the reader reads it. Before, that was no new word: the view stayed until the word after it.
    let mut s = looked(300.0);
    s.say(10, 0, "Locked");
    s.until(8.0);
    s.present(true);
    s.say(10, 1, "Locked");
    s.until(8.1);
    assert!(!s.voice.free.holds());
    // Or taken as the voice stops (as Idris Abkar's 56:7:1, 1.5 s before the end of 56:6), not borne out.
    let mut s = Scene::read("Locked");
    s.say(10, 0, "Locked");
    s.until(2.5);
    s.present(false);
    s.until(4.7);
    s.frame(4.7 + FRAME, Some(300.0), Vec::new());
    s.until(6.5);
    assert!(s.voice.free.holds());
    s.present(true);
    s.say(10, 1, "Locked");
    let frames = s.until(8.0);
    assert!(!s.voice.free.holds() && frames.iter().any(|(_, f)| f.says("Moving to 2:4")), "{:?}", sequence(&frames));
}
