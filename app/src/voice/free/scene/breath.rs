//! A breath at a pause mark: the pointer waits in the gap after the word, and goes on once the next word is heard.

use super::*;

/// 2:3 and 2:4's first two words read (2:4:2, word 11, bears a pause mark), the voice gone at its end (a breath) and the
/// listener running on into 2:4:3 meanwhile; the gap after 2:4:2 is at x 135.
fn breathed() -> Scene {
    let mut s = Scene::read("Locked");
    s.voice.set_stops(&[loc(11)]);
    for (k, letter) in [(10, 0), (10, 2), (11, 0), (11, 3)] {
        s.say(k, letter, "Locked");
        let next = s.t + 0.32;
        s.until(next);
    }
    s.present(false);
    s.until(s.t + 0.4);
    s.say(12, 1, "Locked");
    s.until(s.t + 2.0);
    s
}

fn x(s: &Scene) -> f32 {
    s.voice.marker.dot().expect("the dot").x
}

#[test]
fn a_breath_at_a_pause_mark_holds_in_the_gap_after_it() {
    let s = breathed();
    assert!((x(&s) - 135.0).abs() < 1.0, "{}", x(&s));
    // With the setting off, the listener's run on into 2:4:3 is followed.
    let mut s = Scene::read_to(9, "Locked", Settings { motion: quran_core::settings::VoiceMotion { hold_at_breath: false, ..Default::default() }, ..Settings::default() });
    s.voice.set_stops(&[loc(11)]);
    for (k, letter) in [(10, 0), (10, 2), (11, 0), (11, 3)] {
        s.say(k, letter, "Locked");
        let next = s.t + 0.32;
        s.until(next);
    }
    s.present(false);
    s.say(12, 1, "Locked");
    s.until(s.t + 1.0);
    assert!(x(&s) < 130.0, "{}", x(&s));
}

#[test]
fn the_next_words_first_letter_heard_sure_moves_on() {
    let mut s = breathed();
    s.present(true);
    s.say(12, 0, "Locked");
    let xs: Vec<f32> = (0..30).map(|_| (s.until(s.t + FRAME), x(&s)).1).collect();
    assert!(x(&s) < 128.0, "{}", x(&s));
    // On from the gap, never back to the word's end first.
    assert!(xs.windows(2).all(|w| w[1] <= w[0] + 0.01) && xs[0] <= 135.5, "{xs:?}");
}

#[test]
fn a_repeat_after_the_breath_keeps_the_pointer_in_the_gap() {
    let mut s = breathed();
    s.present(true);
    for letter in [0, 2] {
        s.say(10, letter, "Locked");
        let next = s.t + 0.32;
        s.until(next);
    }
    s.until(s.t + 1.0);
    assert!((x(&s) - 135.0).abs() < 1.0, "{}", x(&s));
}

#[test]
fn the_next_word_heard_unsure_is_moved_into_slowly() {
    let moved = |state: &str, conf: f32| {
        let mut s = breathed();
        s.present(true);
        s.say_as(12, 0, state, conf);
        s.until(s.t + 0.4);
        135.0 - x(&s)
    };
    let (sure, unsure) = (moved("Locked", 0.97), moved("Locked", 0.4));
    assert!(unsure > 0.0 && unsure < sure / 2.0 && moved("Tentative", 0.9) < sure / 2.0, "{sure} {unsure}");
}
