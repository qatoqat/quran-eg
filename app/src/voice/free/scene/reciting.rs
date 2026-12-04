//! A scroll while the reader recites, a breath or a stop inside the recitation included: followed as ever.

use super::read_on::{counted, read_on, sequence};
use super::*;

/// Reads 2:4 from 2.2 s, a word every 0.64 s; a breath of `gap` s at its end (the voice absent), the view scrolled
/// far off the place read `at` s into it; then the reading on from 2:5. Whether the view was the reader's after the
/// scroll, when the reading went on, and the frames.
fn breath(gap: f64, at: f64) -> (bool, f64, Vec<(f64, Shown)>) {
    let mut s = Scene::read("Locked");
    for k in 10..=12 {
        s.say(k, 0, "Locked");
        let next = s.t + 0.64;
        s.until(next);
    }
    s.present(false);
    let scroll = s.t + at;
    s.until(scroll);
    s.frame(s.t + FRAME, Some(s.dy + 600.0), Vec::new());
    let held = s.voice.free.holds();
    let on = scroll + gap - at;
    s.until(on);
    (held, on, read_on(&mut s, 13, on + 7.0))
}

#[test]
fn a_scroll_in_a_breath_is_counted_down_to_as_a_scroll_while_reading() {
    // Before, a breath of 0.3 s or more was a silence: the view was the reader's, and the next word took it back at once.
    for (gap, at) in [(0.3, 0.15), (0.6, 0.3), (1.2, 0.6), (1.9, 1.0)] {
        let (held, on, frames) = breath(gap, at);
        let seq = sequence(&frames);
        let moving = frames.iter().find(|(_, f)| f.says("Moving to 2:5")).map(|f| f.0 - on);
        let gone = frames.iter().find(|(_, f)| f.steer.go_to.is_some()).map(|f| f.0 - on);
        assert!(!held, "{gap}");
        // (Counted down from the scroll, the place heard then off screen: the far wait, as while reading.)
        assert!(moving.is_some_and(|t| t < 1.5) && gone.is_some_and(|t| t + gap - at >= 4.9), "{gap}: {moving:?} {gone:?} {seq:?}");
        assert!(frames.iter().all(|(_, f)| !f.says("Last read")), "{gap}: {seq:?}");
    }
    // A stop as long as a look elsewhere is a silence: the view the reader's, at once or once the voice has been absent
    // that long, and reading on right after the place left is counted down to as after any move of theirs.
    for at in [2.1, 1.0] {
        let (held, on, frames) = breath(4.0, at);
        let (moving, gone) = counted(&frames, "2:5", on);
        assert!(held == (at > 2.0) && moving.is_some_and(|t| t < 1.6) && gone.is_some_and(|(t, to)| t >= 4.0 && to.verse >= 5), "{at}: {gone:?}");
        assert!(frames.iter().all(|(_, f)| !f.says("Sounds like") && !f.says("Last read")), "{at}: {:?}", sequence(&frames));
    }
}

#[test]
fn a_scroll_mid_ayah_while_reading_is_counted_down_to_once_the_reading_goes_on_not_sounds_like_for_good() {
    // The view scrolled as the reader begins 2:4:3: the place heard off screen sounds like the ayah being read (itself).
    // Before, "Sounds like 2:4" waited for the reader's word however far they read on.
    let mut s = Scene::read("Locked");
    for k in 10..=11 {
        for letter in [0, 2] {
            s.say(k, letter, "Locked");
            let next = s.t + 0.32;
            s.until(next);
        }
    }
    s.say(12, 0, "Locked");
    let next = s.t + 0.32;
    s.until(next);
    s.frame(s.t + FRAME, Some(s.dy + 600.0), Vec::new());
    let from = s.t;
    s.say(12, 2, "Locked");
    let next = s.t + 0.32;
    let mut frames = s.until(next);
    frames.extend(read_on(&mut s, 13, from + 9.0));
    let seq = sequence(&frames);
    let moving = frames.iter().find(|(_, f)| f.says("Moving to 2:5")).map(|f| f.0 - from);
    let gone = frames.iter().find_map(|(t, f)| Some((t - from, f.steer.go_to?)));
    assert!(frames.iter().all(|(_, f)| !f.says("Sounds like")), "{seq:?}");
    assert!(moving.is_some_and(|t| t < 2.0) && gone.is_some_and(|(t, _)| t >= 5.0), "{moving:?} {gone:?} {seq:?}");
}
