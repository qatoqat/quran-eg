//! Memorizing's flashlight by voice: the last word recited for sure, the one the voice may light. While memorizing, a
//! word shown before it is recited gives it away, so this errs on the side of lighting nothing, even when the listener
//! is wrong for a moment. Only Locked reports with a plan count, by their plan's evidence (no display lead, nor the
//! plan's run-on). Counted reports a word on at most from one to the next make a run; a step further on (a word
//! dropped, or a guess ahead), back, far, or into another surah starts another. A word is recited once a report in its
//! run has gone on to the next word, or once the reader stopped after it: its last letter evidenced (a word reached
//! from the one before in the run), then the voice gone for a moment, its last letter voiced before it went. A last
//! letter heard while the voice goes on (a letter held, or a word misheard) waits for the next word or the stop. A step
//! back behind the word heard takes it back to the word before the report's (a word or two; a Locked report further
//! back forgets it), never to a word before its run; far away, in another surah, of no ayah, or the listener lost:
//! forgotten.

use super::link::{Heard, Loc};
use super::motion::Reading;
#[cfg(test)]
use crate::reader::Slot;

/// Words back from the word heard a Locked report may be for it to be taken back, not forgotten.
const NEAR: u32 = 2;
/// Words away a report is far (as a jump on screen is): the word heard is forgotten, and a run ends.
const FAR: u32 = 20;
/// Where in its word the evidence's letter ends once it is the last (a word's letters end at 0.95 of it).
const LAST: f32 = 0.93;
/// Seconds the voice stays gone (past the presence's own 0.2 s carry) before the reader has stopped after a word.
const STOPPED: f64 = 0.2;
/// Seconds past the voice's last loud level a last letter's evidence may be and still be voiced.
const VOICED: f32 = 0.1;
/// Runs of words heard for sure kept, for the trail (the words it went over that were not heard are told apart).
const RUNS: usize = 16;

/// A word heard: the report that heard it (its place, and its index in the whole Quran), the word's index, and the first
/// word of its run (the words from there to it were recited in a row).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Word {
    at: Loc,
    index: u32,
    word: u32,
    from: u32,
}

/// The last report counted: its surah, and the word its evidence is on.
#[derive(Clone, Copy, Debug)]
struct Count {
    surah: u16,
    word: u32,
}

/// A report's evidence: its word, whether its letter is the word's last, and its audio time (s).
#[derive(Clone, Copy, Debug)]
struct Evidence {
    word: u32,
    last: bool,
    at: f32,
}

#[derive(Default)]
pub struct Ear {
    heard: Option<Word>,
    last: Option<Count>,
    /// The first word of the run going on.
    from: u32,
    /// A word whose last letter the last reports are on, reached from the word before in its run, and that letter's
    /// audio time: recited once the reader stops after it.
    ending: Option<(Word, f32)>,
    /// Since when (clock time) the voice is gone, and the audio time of its last loud level.
    gone: Option<(f64, Option<f32>)>,
    /// The latest runs heard for sure (first and last word), the newest last.
    runs: std::collections::VecDeque<(u32, u32)>,
}

impl Ear {
    /// Takes in a report of the listener (`reading`: how it follows, none when lost).
    pub fn heard(&mut self, h: &Heard, reading: Option<Reading>) {
        let Some(reading) = reading.filter(|_| h.loc.0 > 0 && h.loc.1 > 0) else {
            (self.heard, self.last, self.ending) = (None, None, None);
            return;
        };
        let (locked, ev) = (reading == Reading::Locked, evidence(h));
        let word = ev.map_or(h.word, |e| e.word);
        let away = |surah: u16, w: u32| surah != h.loc.0 || w.abs_diff(h.word) > FAR;
        if self.heard.is_some_and(|w| away(w.at.0, w.word) || (locked && word + NEAR < w.word)) {
            self.heard = None;
        }
        if self.last.is_some_and(|c| away(c.surah, c.word)) {
            self.last = None;
        }
        // A report on another word, or a Locked one short of the last letter: the ending word is not waited for.
        if self.ending.is_some_and(|(e, _)| e.word != word || (locked && ev.is_some_and(|e| !e.last))) {
            self.ending = None;
        }
        let Some(ev) = ev.filter(|_| locked) else { return };
        let w = ev.word;
        let (on, back) = (self.last.filter(|c| c.word == w || c.word + 1 == w), self.last.is_some_and(|c| w < c.word));
        if on.is_none() {
            self.from = w;
        }
        self.last = Some(Count { surah: h.loc.0, word: w });
        let here = |word: u32, from: u32| Word { at: h.loc, index: h.word, word, from };
        // A step back behind the word heard: to the word before this report's, if it was recited in the word heard's run.
        let finished = w.saturating_sub(1);
        if let Some(was) = self.heard.filter(|was| back && finished < was.word) {
            self.set((finished >= was.from).then(|| here(finished, was.from)));
        }
        if let Some(done) = w.checked_sub(1).filter(|&d| d >= self.from && self.heard.is_none_or(|was| d > was.word)) {
            let from = self.reach(self.from);
            self.set(Some(here(done, from)));
        }
        if ev.last && w > self.from && self.heard.is_none_or(|was| w > was.word) {
            self.ending = Some((here(w, self.from), ev.at));
        }
    }

    /// The reader's voice came back or went (`present`), the audio time of its last loud level (`loud`), at clock time
    /// `now`.
    pub fn voice(&mut self, present: bool, loud: Option<f32>, now: f64) {
        self.gone = (!present).then(|| (self.gone.map_or(now, |g| g.0), loud));
    }

    /// At clock time `now`: the ending word is heard once the voice has been gone `STOPPED`, its last letter voiced
    /// before it went.
    pub fn tick(&mut self, now: f64) {
        let (Some((word, at)), Some((since, loud))) = (self.ending, self.gone) else { return };
        if now - since < STOPPED {
            return;
        }
        self.ending = None;
        if loud.is_some_and(|l| at <= l + VOICED) && self.heard.is_none_or(|was| word.word > was.word) {
            let from = self.reach(word.from);
            self.set(Some(Word { from, ..word }));
        }
    }

    /// Seconds until `tick` may hear the ending word, if one waits with the voice gone.
    pub fn due(&self, now: f64) -> Option<f32> {
        self.ending?;
        let (since, _) = self.gone?;
        Some((since + STOPPED - now).max(0.0) as f32)
    }

    /// The first word recited in a row up to a word heard in a run from `from`: the word heard's own run's, if this one
    /// began within it or at the word after it (one stretch read in a row across an outlier or a step back).
    fn reach(&self, from: u32) -> u32 {
        self.heard.filter(|was| (was.from..=was.word + 1).contains(&from)).map_or(from, |was| was.from)
    }

    fn set(&mut self, word: Option<Word>) {
        if let Some(w) = word {
            if self.runs.back().is_some_and(|r| r.0 == w.from) {
                self.runs.pop_back();
            }
            self.runs.push_back((w.from, w.word));
            if self.runs.len() > RUNS {
                self.runs.pop_front();
            }
        }
        self.heard = word;
    }

    /// The index in `words` of the word heard for sure, if it is an ayah's word on screen (its report's word anchors the
    /// count back among them, in which only the ayahs' words count: not a basmala's).
    #[cfg(test)]
    pub fn word(&self, words: &[Slot]) -> Option<usize> {
        let w = self.heard?;
        let mut j = words.binary_search_by(|(l, ..)| l.cmp(&w.at)).ok()?;
        for _ in 0..w.index.checked_sub(w.word)? {
            j = (0..j).rev().find(|&k| words[k].0.1 > 0)?;
        }
        (words[j].0.1 > 0).then_some(j)
    }

    /// How many words before the word heard were recited in a row up to it.
    #[cfg(test)]
    pub fn behind(&self) -> u32 {
        self.heard.map_or(0, |w| w.word - w.from)
    }

    /// The index in the whole Quran of the word heard for sure.
    pub fn index(&self) -> Option<u32> {
        self.heard.map(|w| w.word)
    }

    /// Whether word `i` (its index in the whole Quran) was heard for sure in one of the latest runs.
    pub fn recognised(&self, i: u32) -> bool {
        self.runs.iter().any(|r| (r.0..=r.1).contains(&i))
    }
}

/// What a report's plan evidences (no further on than the report's word): a word's last letter only where the listener
/// says where the letter ends.
fn evidence(h: &Heard) -> Option<Evidence> {
    let p = h.plan.as_ref()?;
    Some(if p.ev.0 <= h.word {
        Evidence { word: p.ev.0, last: p.ev_end.is_some_and(|e| e - p.ev.0 as f32 >= LAST), at: h.t - p.age }
    } else {
        Evidence { word: h.word, last: false, at: h.t }
    })
}

#[cfg(test)]
mod tests;
