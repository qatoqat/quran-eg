//! A breath: the reader stops at an ayah's end or at a pause mark, silent or breathing (the voice gone, or the listener
//! Paused there). The pointer waits in the gap after that word (on the ayah's end mark) instead of running on with the
//! listener's guesses in the pause. With the voice back, the listener's evidence on the next word (its first letter
//! heard, or further into it) lets it go: at once when Locked and sure, slowly when unsure. Evidence on the word breathed
//! after is followed, the pointer kept in the gap; evidence before it (the reader going back over what they read) is not
//! followed; evidence far back or ahead lets it go, to be followed as any other place.

use super::motion::Reading;

/// Where in a word's position the gap after it is (its letters end at 0.95).
pub const GAP: f32 = 0.999;
/// Confidence from which a Locked report lets the pointer go at once.
const SURE: f32 = 0.75;
/// Words back, and ahead, of the word breathed after beyond which a report lets the hold go.
const BACK: u32 = 20;
const ON: u32 = 2;

/// What a report does to a breath held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Not followed: the pointer stays in the gap.
    Hold,
    /// Followed, the pointer kept in the gap (a report on the word breathed after).
    Keep,
    /// Followed, the pointer moving in slowly from the gap.
    Slow,
    /// Followed as any other.
    Go,
}

#[derive(Debug, Default)]
pub struct Breath {
    /// The word breathed after (its index in the whole Quran), while held.
    word: Option<u32>,
    /// Whether the voice is present (none: the listener sends no levels).
    voice: Option<bool>,
}

impl Breath {
    /// The voice came back or went.
    pub fn voice(&mut self, present: bool) {
        self.voice = Some(present);
    }

    /// A breath with the reading at `pos` (index plus share read): held after the word it is at the end of, or the one
    /// before when only just into the next (the listener ran on), if `stop` says that word ends an ayah or bears a pause
    /// mark.
    pub fn take(&mut self, pos: f32, stop: impl Fn(u32) -> bool) {
        if self.word.is_some() || pos < 0.0 {
            return;
        }
        let (w, f) = (pos as u32, pos.fract());
        self.word = if f >= 0.5 { Some(w).filter(|&w| stop(w)) } else { w.checked_sub(1).filter(|&w| stop(w)) };
    }

    /// Where the pointer is held: in the gap after the word breathed after.
    pub fn at(&self) -> Option<f32> {
        self.word.map(|w| w as f32 + GAP)
    }

    /// A report whose evidence is on word `ev`, followed as `reading` (none: lost) and sure of it by `conf`.
    pub fn heard(&mut self, ev: u32, reading: Option<Reading>, conf: f32) -> Verdict {
        let Some(w) = self.word else { return Verdict::Go };
        if ev + BACK < w || ev > w + ON {
            self.word = None;
            return Verdict::Go;
        }
        if ev == w && reading.is_some() {
            return Verdict::Keep;
        }
        if self.voice == Some(false) || ev < w || matches!(reading, None | Some(Reading::Paused)) {
            return Verdict::Hold;
        }
        self.word = None;
        if reading == Some(Reading::Locked) && conf >= SURE { Verdict::Go } else { Verdict::Slow }
    }

    /// Let go (the setting off, or listening over).
    pub fn release(&mut self) {
        self.word = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_breath_holds_after_a_stop_word_and_the_next_words_first_letter_lets_it_go() {
        let stop = |w: u32| w == 10;
        let mut b = Breath::default();
        // Mid-word, or after a word with no stop: nothing held.
        b.take(10.3, stop);
        b.take(9.8, stop);
        assert_eq!(b.at(), None);
        // At the stop word's end, or just into the next (the listener ran on): held in the gap after it.
        b.take(11.1, stop);
        assert_eq!(b.at(), Some(10.0 + GAP));
        b.voice(false);
        assert_eq!(b.heard(11, Some(Reading::Locked), 0.97), Verdict::Hold, "the voice still gone");
        b.voice(true);
        assert_eq!(b.heard(8, Some(Reading::Locked), 0.97), Verdict::Hold, "a repeat");
        assert_eq!(b.heard(10, Some(Reading::Paused), 0.97), Verdict::Keep, "the word breathed after");
        assert_eq!(b.heard(11, Some(Reading::Paused), 0.97), Verdict::Hold);
        assert_eq!(b.heard(11, Some(Reading::Locked), 0.97), Verdict::Go);
        assert_eq!(b.at(), None);
        // Unsure: slowly. Far off: followed as any other.
        b.take(10.9, stop);
        assert_eq!(b.heard(11, Some(Reading::Tentative), 0.9), Verdict::Slow);
        b.take(10.9, stop);
        assert_eq!(b.heard(14, Some(Reading::Locked), 0.97), Verdict::Go);
        assert_eq!(b.at(), None);
    }
}
