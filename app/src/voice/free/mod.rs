//! The view left where the reader put it: a move of theirs in a silence (no voice heard for longer than a breath, or
//! nothing read on for a while) is theirs until they read on, so they can look back or ahead; the pointer neither keeps
//! its line in view nor takes them anywhere meanwhile, and once the place last read has been out of view for a moment
//! (not merely gone on to where the reading goes on, as a page turned) a toast offers to go back to it. Reading on, it
//! is followed again as after any move of theirs (off screen, counted down to). A move in a breath is followed as one
//! while reading. What the listener went on to in the silence is not read: the place last
//! read is before it, and hearing it again as the voice comes back is no reading on there until borne out.

use egui::Rect;
use quran_core::reference::{verses_in, words_in};

use super::link::{Heard, Loc};
use super::presence::CARRY;
use crate::reader::Slot;

/// Seconds the levels must have said the voice is absent before the reader counts as silent: longer than the breaths
/// and stops inside a recitation (95% of them in public murattal recordings, as these levels see them, are over within
/// 1.9 s), shorter than a stop to look elsewhere. Seconds with no new word heard after which the reader counts as
/// silent while the levels are unknown or stale (a listener that sends no levels, or none lately), and seconds the
/// place last read must be out of view before the toast shows.
const QUIET: f64 = 2.0;
const STILL: f64 = 2.5;
const SHOW_AFTER: f64 = 1.5;
/// Seconds the voice must go on after a word is reported for it to count as read.
const SOUNDED: f64 = 0.3;
/// Words after a word that are reading on from it, and after the place last read that a view may begin at and still go
/// on from it (no toast).
const ON: u32 = 6;
const NEXT: u32 = 8;
/// Words after a report held (one of a word the listener went on to in the silence) that bear it out.
const AFTER: u32 = 3;

#[derive(Debug, Default)]
pub struct Free {
    /// Whether the listener's levels say the voice is present (none: it sends no levels), since when they say it is
    /// absent, and when the listener last sent news.
    levels: Option<bool>,
    absent: Option<f64>,
    news: f64,
    /// The last word heard with the voice present (its index in the whole Quran), and since when.
    word: Option<(u32, f64)>,
    /// The last word read (Locked, or Drifting with the voice present, and borne out): its place and index; and the
    /// word reported after it, until it is borne out.
    read: Option<(Loc, u32)>,
    said: Option<Said>,
    /// The place last read when the reader moved the view in a silence: the view is theirs while it is set. And they
    /// moved it while the voice was absent, not yet for `QUIET` s: theirs once it has been (unless the voice is back
    /// first: a breath).
    at: Option<(Loc, u32)>,
    early: bool,
    /// The furthest word the listener went on to while the voice was absent; and a report of a word it went on to so,
    /// heard with the voice back while the view is the reader's: no reading on until borne out.
    drift: Option<u32>,
    held: Option<Heard>,
    /// Since when that place has been out of view, and whether the toast was dismissed.
    away: Option<f64>,
    dismissed: bool,
}

/// A word reported read, not yet borne out: where and which, when, whether it begins another ayah than the word
/// before, and whether the voice has gone on since.
#[derive(Debug, Clone, Copy)]
struct Said {
    loc: Loc,
    word: u32,
    at: f64,
    crossing: bool,
    voiced: bool,
}

impl Free {
    /// The listener's levels at `now`: the voice present or not.
    pub fn voice(&mut self, present: bool, now: f64) {
        if !present && self.levels != Some(false) {
            // (Absent since a little before the levels say so.)
            self.settle(now - CARRY);
            if let Some(said) = &mut self.said {
                said.voiced = false;
            }
            self.absent = Some(now);
        } else if present {
            // Back before another word: the word reported last goes on being said.
            if self.levels == Some(false)
                && let Some(said) = &mut self.said
            {
                (said.voiced, said.at) = (true, now);
            }
            (self.absent, self.early) = (None, false);
        }
        (self.levels, self.news) = (Some(present), now);
    }

    /// The listener's report `h`, at `now`: the reports to take in now. While the view is the reader's, none heard in
    /// the silence (the pointer stays at the place last read, and the words the listener skipped as it drifted on are
    /// none the reader skipped), and one of a word it went on to so (drifting there, or past the words that read on
    /// from the place left) is held: no reading on until a report a little after it, or of a word it never went on to.
    pub fn gate(&mut self, h: Heard, now: f64) -> Vec<Heard> {
        self.news = now;
        let reads = h.loc.0 > 0 && h.loc.1 > 0 && matches!(h.state.as_str(), "Locked" | "Drifting");
        if self.levels == Some(false) {
            if reads {
                self.drift = self.drift.max(Some(h.word));
            }
            return if self.at.is_some() { Vec::new() } else { vec![h] };
        }
        if let Some(held) = self.held.take()
            && reads
            && h.word > held.word
            && h.word <= held.word + AFTER
        {
            self.drift = None;
            return vec![held, h];
        }
        if let (Some((_, left)), Some(drift)) = (self.at, self.drift)
            && reads
            && h.word > left
            && h.word <= drift
            && (h.state == "Drifting" || h.word > left + ON)
        {
            self.held = Some(h);
            return Vec::new();
        }
        if reads {
            self.drift = None;
        }
        vec![h]
    }

    /// A report of `word` at `loc` in `state` taken in at `now`: whether the reader read on from a view of theirs (a new
    /// word, not the last heard nor the place left, read). It is followed again.
    pub fn heard(&mut self, word: u32, loc: Loc, state: &str, now: f64) -> bool {
        self.news = now;
        // (A word heard in the silence, or a search, is none: the reader may read it once the voice is back.)
        let new = self.levels != Some(false) && matches!(state, "Locked" | "Drifting") && self.word.is_none_or(|(w, _)| w != word);
        if new {
            self.word = Some((word, now));
        }
        self.settle(now);
        let reads = loc.0 > 0
            && loc.1 > 0
            && match state {
                "Locked" => self.levels != Some(false),
                "Drifting" => self.levels == Some(true),
                _ => false,
            };
        if !reads || self.at.is_some_and(|(_, left)| !new || word == left) {
            return false;
        }
        self.said(loc, word, now);
        let on = self.at.is_some();
        if on {
            self.end();
        }
        on
    }

    /// Word `word` at `loc` reported read at `now`: the word reported before it is borne out when this one is a little
    /// after it.
    fn said(&mut self, loc: Loc, word: u32, now: f64) {
        let ayah = |l: Loc| (l.0, l.1);
        let crossing = match self.said {
            Some(said) if said.word == word => return,
            Some(said) => {
                if word > said.word && word <= said.word + ON {
                    self.read = Some((said.loc, said.word));
                }
                ayah(said.loc) != ayah(loc)
            }
            None => self.read.is_some_and(|(l, _)| ayah(l) != ayah(loc)),
        };
        self.said = Some(Said { loc, word, at: now, crossing, voiced: self.levels != Some(false) });
    }

    /// The word reported last is read once the voice has gone on for `SOUNDED` s after it, by `now`; but an ayah's
    /// first word only once the next is heard (a listener may take it while the ayah before ends, and the reader stop
    /// there).
    fn settle(&mut self, now: f64) {
        if let Some(said) = self.said
            && said.voiced
            && !said.crossing
            && now - said.at >= SOUNDED
        {
            (self.read, self.said) = (Some((said.loc, said.word)), None);
        }
    }

    /// Whether the reader is silent at `now`: no voice in the levels for `QUIET` s, or (`ok` false) no audio from the
    /// microphone; the levels unknown or stale, nothing read on for `STILL` s.
    pub fn silent(&self, now: f64, ok: bool) -> bool {
        let unknown = self.levels.is_none() || now - self.news >= STILL;
        !ok || self.absent.is_some_and(|since| now - since >= QUIET) || (unknown && self.word.is_none_or(|(_, since)| now - since >= STILL))
    }

    /// The reader moved the view at `now` (`ok`: the microphone sends audio): in a silence, it is theirs; with the voice
    /// absent a moment, once the silence has lasted.
    pub fn touched(&mut self, now: f64, ok: bool) {
        if self.silent(now, ok) {
            self.moved(now);
        } else {
            self.early |= self.absent.is_some();
        }
    }

    /// A move of the reader's while the voice was absent: theirs once the silence has lasted, by `now`. Else, while it
    /// may still, seconds until it has.
    pub fn tick(&mut self, now: f64, ok: bool) -> Option<f32> {
        if !self.early {
            return None;
        }
        if self.silent(now, ok) {
            self.early = false;
            self.moved(now);
            return None;
        }
        self.absent.map(|since| (since + QUIET - now).max(0.0) as f32)
    }

    /// The reader moved the view in a silence at `now`: it is theirs, the place last read kept from their first move. A
    /// toast they dismissed shows again.
    fn moved(&mut self, now: f64) {
        self.settle(now);
        if self.at.is_none() {
            self.at = self.read;
            // (A word heard after it, not borne out, is none heard: the reader may read it once the voice is back.)
            if self.levels.is_some() && self.word.is_some_and(|(w, _)| self.at.is_some_and(|(_, left)| w > left)) {
                self.word = None;
            }
        }
        if self.dismissed {
            (self.dismissed, self.away) = (false, None);
        }
    }

    /// The view is the reader's.
    pub fn holds(&self) -> bool {
        self.at.is_some()
    }

    /// The place to offer to go back to at `now`, the view showing `words` in `area`; else when to look again (s). None
    /// while the place is in view, or the view begins a little after it.
    pub fn note(&mut self, words: &[Slot], area: Rect, now: f64) -> (Option<Loc>, Option<f32>) {
        let Some((loc, _)) = self.at else { return (None, None) };
        let shown = words.iter().filter(|w| area.contains(w.1.center()));
        let mut ayah = shown.clone().filter(|w| w.0.1 > 0);
        if shown.clone().any(|w| w.0 == loc) || ayah.next().is_some_and(|w| words_on(loc, w.0, NEXT).is_some()) {
            (self.away, self.dismissed) = (None, false);
            return (None, None);
        }
        let away = now - *self.away.get_or_insert(now);
        if self.dismissed {
            (None, None)
        } else if away >= SHOW_AFTER {
            (Some(loc), None)
        } else {
            (None, Some((SHOW_AFTER - away) as f32))
        }
    }

    /// The reader went back to the place last read: it is followed again.
    pub fn back(&mut self) {
        self.end();
    }

    pub fn dismiss(&mut self) {
        self.dismissed = true;
    }

    /// A listener joined anew, or listening stopped.
    pub fn reset(&mut self) {
        *self = Free::default();
    }

    fn end(&mut self) {
        (self.at, self.away, self.dismissed, self.held) = (None, None, false, None);
    }
}

/// Words from `from` on to `to` (1: the next word), when `to` is after it by no more than `most`.
fn words_on(from: Loc, to: Loc, most: u32) -> Option<u32> {
    let (mut s, mut a) = (from.0, from.1);
    let mut n = 0;
    let mut gone = u32::from(from.2);
    while (s, a) != (to.0, to.1) {
        n += u32::try_from(words_in(s, a)?).ok()?.checked_sub(gone)?;
        (s, a, gone) = if a < verses_in(s)? { (s, a + 1, 0) } else { (s + 1, 1, 0) };
        if n > most {
            return None;
        }
    }
    let n = (n + u32::from(to.2)).checked_sub(gone)?;
    (n > 0 && n <= most).then_some(n)
}

#[cfg(test)]
mod scene;
#[cfg(test)]
mod tests;
