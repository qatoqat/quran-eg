//! Memorizing's flashlight: the hidden words under the mouse and under the voice pointer fade in where they are, and
//! out again once it has gone on. Each word fades as a whole (no letter is left half lit at a rim).

use egui::Pos2;

use super::hifz::Loc;
use super::paint::Slot;

/// Seconds a word takes to light from hidden to whole, and to go out again.
pub const LIGHT_IN: f32 = 0.15;
pub const LIGHT_OUT: f32 = 0.6;
/// The longest step a fade takes at one frame (s): after a stall it goes on from where it was, not to its end.
const MAX_STEP: f32 = 0.1;

/// The words lit or going out.
#[derive(Default)]
pub struct Light {
    /// Each word's light (0 … 1) and where it goes.
    words: Vec<(Loc, f32, f32)>,
    /// When it last stepped, while a fade was on.
    last: Option<f64>,
    /// Where the mouse was, and the word it lit there: kept while the mouse rests (the page scrolling under it lights
    /// none of the words going by).
    mouse: Option<(Pos2, Option<Loc>)>,
}

impl Light {
    /// A new frame: every word's light a step nearer where it goes (all of them out unless `on`); frames are asked for
    /// while one comes in, fewer while they only go out, none once all are there.
    pub fn step(&mut self, ctx: &egui::Context, on: bool) {
        if !on {
            self.aim(&[], None, false, None, 0);
        }
        let now = ctx.input(|i| i.time);
        let dt = self.last.map_or_else(|| ctx.input(|i| i.stable_dt), |t| (now - t) as f32);
        self.advance(dt.clamp(0.0, MAX_STEP));
        self.last = None;
        if self.words.iter().any(|w| w.1 < w.2) {
            ctx.request_repaint();
        } else if self.words.iter().any(|w| w.1 > w.2) {
            ctx.request_repaint_after_secs(1.0 / 30.0);
        } else {
            return;
        }
        self.last = Some(now);
    }

    fn advance(&mut self, dt: f32) {
        for w in &mut self.words {
            w.1 = if w.1 < w.2 { (w.1 + dt / LIGHT_IN).min(w.2) } else { (w.1 - dt / LIGHT_OUT).max(w.2) };
        }
        self.words.retain(|w| w.1 > 0.0 || w.2 > 0.0);
    }

    /// Lights the word under `mouse` and `reach` of the ayahs' words either side of it on its line, nearer ones more;
    /// and the voice pointer's word (at its shade: a word heard) and `reach` behind it, no further than the words
    /// recited in a row up to it (never ahead, nor a word dropped: no word is given away). The mouse resting (or `held`:
    /// dragging the page), its word stays the one it had. Whether anything is to change.
    pub fn aim(&mut self, words: &[Slot], mouse: Option<Pos2>, held: bool, voice: Option<(Loc, f32, u8)>, reach: u8) -> bool {
        let moved = |p: Pos2| !held && self.mouse.is_none_or(|m| m.0 != p);
        let word = match mouse {
            Some(p) if moved(p) => under(words, p).map(|i| words[i].0),
            Some(_) => self.mouse.and_then(|m| m.1),
            None => None,
        };
        self.mouse = mouse.map(|p| (p, word));
        let mut want: Vec<(Loc, f32)> = Vec::new();
        let n = usize::from(reach);
        let mut lit = |i: usize, k: usize, by: f32| {
            let level = by * (1.0 - k as f32 / (n + 1) as f32);
            match want.iter_mut().find(|w| w.0 == words[i].0) {
                Some(w) => w.1 = w.1.max(level),
                None => want.push((words[i].0, level)),
            }
        };
        let at = |loc: Loc| words.binary_search_by(|w| w.0.cmp(&loc)).ok().filter(|_| loc.1 > 0);
        if let Some(i) = word.and_then(at) {
            lit(i, 0, 1.0);
            for (k, j) in beside(words, i, n, false).chain(beside(words, i, n, true)) {
                lit(j, k, 1.0);
            }
        }
        if let Some((loc, shade, recited)) = voice
            && let Some(i) = at(loc)
        {
            lit(i, 0, shade);
            for (k, j) in beside(words, i, n.min(usize::from(recited)), false) {
                lit(j, k, shade);
            }
        }
        let mut changed = false;
        for w in &mut self.words {
            let to = want.iter().find(|x| x.0 == w.0).map_or(0.0, |x| x.1);
            changed |= w.2 != to;
            w.2 = to;
        }
        for (at, to) in want {
            if to > 0.0 && !self.words.iter().any(|w| w.0 == at) {
                self.words.push((at, 0.0, to));
                changed = true;
            }
        }
        changed
    }

    /// How far the word is lit (0 … 1).
    pub fn level(&self, at: Loc) -> f32 {
        self.words.iter().find(|w| w.0 == at).map_or(0.0, |w| w.1)
    }

    /// Nothing lit nor going out.
    pub fn clear(&mut self) {
        (self.words, self.last, self.mouse) = (Vec::new(), None, None);
    }
}

/// The ayahs' words on word `i`'s line before it (`after`: after it), nearest first, `reach` at the most, as (how many
/// words away, index); signs between them (an ayah's end, which is no word) are not counted.
fn beside(words: &[Slot], i: usize, reach: usize, after: bool) -> impl Iterator<Item = (usize, usize)> + '_ {
    let side: Box<dyn Iterator<Item = usize>> = if after { Box::new(i + 1..words.len()) } else { Box::new((0..i).rev()) };
    side.take_while(move |&j| same_line(&words[i], &words[j])).filter(|&j| words[j].0.1 > 0).take(reach).zip(1..).map(|(j, k)| (k, j))
}

/// Two words on one line (their boxes are as tall as it).
fn same_line(a: &Slot, b: &Slot) -> bool {
    (a.1.top() - b.1.top()).abs() <= 1.0
}

/// The ayah's word at `p`: the one whose box holds it, or the nearest on its line within half the text size.
fn under(words: &[Slot], p: Pos2) -> Option<usize> {
    let ayah = |w: &(usize, &Slot)| w.1.0.1 > 0 && w.1.1.y_range().contains(p.y);
    let gap = |w: &Slot| (w.1.left() - p.x).max(p.x - w.1.right()).max(0.0);
    let (i, w) = words.iter().enumerate().filter(|w| ayah(w)).min_by(|a, b| gap(a.1).total_cmp(&gap(b.1)))?;
    (gap(w) <= 0.5 * w.3).then_some(i)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Rect, pos2, vec2};

    /// Two lines of four words each, right to left, 50 wide with 10 between (text size 20).
    fn page() -> Vec<Slot> {
        let line = |y: f32, first: u16| (0..4).map(move |k| ((2, 7, first + k), Rect::from_min_size(pos2(240.0 - 60.0 * f32::from(k), y), vec2(50.0, 40.0)), y + 28.0, 20.0));
        line(0.0, 1).chain(line(40.0, 5)).collect()
    }

    fn levels(light: &Light) -> Vec<(u16, f32)> {
        let mut out: Vec<_> = light.words.iter().map(|w| (w.0.2, w.2)).collect();
        out.sort_by_key(|w| w.0);
        out
    }

    #[test]
    fn a_word_fades_in_quickly_and_out_slowly_from_where_it_is() {
        let (words, mut light) = (page(), Light::default());
        assert!(light.aim(&words, Some(pos2(265.0, 20.0)), false, None, 0));
        assert!(!light.aim(&words, Some(pos2(270.0, 20.0)), false, None, 0), "the same word");
        light.advance(LIGHT_IN / 2.0);
        assert!((light.level((2, 7, 1)) - 0.5).abs() < 1e-5);
        light.advance(LIGHT_IN / 2.0);
        assert_eq!(light.level((2, 7, 1)), 1.0);
        // The mouse gone: out over LIGHT_OUT; back halfway, in again from there.
        assert!(light.aim(&words, None, false, None, 0));
        light.advance(LIGHT_OUT / 4.0);
        assert!((light.level((2, 7, 1)) - 0.75).abs() < 1e-5);
        light.aim(&words, Some(pos2(265.0, 20.0)), false, None, 0);
        light.advance(LIGHT_IN / 10.0);
        assert!((light.level((2, 7, 1)) - 0.85).abs() < 1e-5);
        light.aim(&words, None, false, None, 0);
        light.advance(LIGHT_OUT);
        assert!(light.words.is_empty(), "forgotten once out");
    }

    #[test]
    fn the_mouse_lights_its_word_and_its_neighbours_on_the_line() {
        let (words, mut light) = (page(), Light::default());
        // Word 2 (180..230), reaching one word either side: nearer is brighter, nothing on the next line.
        light.aim(&words, Some(pos2(200.0, 10.0)), false, None, 1);
        assert_eq!(levels(&light), [(1, 0.5), (2, 1.0), (3, 0.5)]);
        // The line's first word reaching two: only the line's words.
        light.aim(&words, Some(pos2(250.0, 60.0)), false, None, 2);
        let third = 1.0 - 2.0 / 3.0;
        assert_eq!(levels(&light), [(1, 0.0), (2, 0.0), (3, 0.0), (5, 1.0), (6, 1.0 - 1.0 / 3.0), (7, third)]);
        // In the gap between two words: the nearer; far off the line's end, none.
        light.aim(&words, Some(pos2(173.0, 10.0)), false, None, 0);
        assert_eq!(levels(&light).iter().filter(|w| w.1 > 0.0).collect::<Vec<_>>(), [&(3, 1.0)]);
        light.aim(&words, Some(pos2(20.0, 10.0)), false, None, 0);
        assert!(levels(&light).iter().all(|w| w.1 == 0.0));
    }

    #[test]
    fn the_voice_lights_its_word_and_those_behind_it_never_ahead() {
        let (words, mut light) = (page(), Light::default());
        light.aim(&words, None, false, Some(((2, 7, 7), 0.8, 9)), 2);
        let want = [(5, 0.8 / 3.0), (6, 0.8 * 2.0 / 3.0), (7, 0.8)];
        assert!(levels(&light).iter().zip(want).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 1e-6), "{:?}", levels(&light));
        // The line's first word: nothing behind it on its line. Off screen: nothing.
        light.aim(&words, None, false, Some(((2, 7, 5), 1.0, 9)), 2);
        assert_eq!(levels(&light).into_iter().filter(|w| w.1 > 0.0).collect::<Vec<_>>(), [(5, 1.0)]);
        light.aim(&words, None, false, Some(((3, 1, 1), 1.0, 9)), 2);
        assert!(levels(&light).iter().all(|w| w.1 == 0.0));
        // With the mouse on the same word: the brighter of the two.
        light.aim(&words, Some(pos2(200.0, 50.0)), false, Some(((2, 7, 6), 0.5, 9)), 1);
        assert_eq!(levels(&light).into_iter().filter(|w| w.1 > 0.0).collect::<Vec<_>>(), [(5, 0.5), (6, 1.0), (7, 0.5)]);
    }

    #[test]
    fn the_voice_reaches_back_only_over_the_words_recited_in_a_row_up_to_it() {
        // 2:7:7 heard, 2:7:6 recited in a row before it, 2:7:5 dropped (the run started on 2:7:6): reaching two, 2:7:5 stays
        // hidden; with none recited before it in a row, the word alone.
        let (words, mut light) = (page(), Light::default());
        let lit = |light: &Light| light.words.iter().filter(|w| w.2 > 0.0).map(|w| w.0.2).collect::<Vec<_>>();
        light.aim(&words, None, false, Some(((2, 7, 7), 1.0, 1)), 2);
        assert_eq!(lit(&light), [7, 6]);
        light.aim(&words, None, false, Some(((2, 7, 7), 1.0, 0)), 2);
        assert_eq!(lit(&light), [7]);
        // The mouse is not held back by it.
        light.aim(&words, Some(pos2(140.0, 60.0)), false, Some(((2, 7, 7), 1.0, 0)), 1);
        assert_eq!(lit(&light), [7, 6, 8]);
    }

    #[test]
    fn reach_counts_the_ayahs_words_not_the_signs_between_them() {
        // One line: 2:7's last two words, its end (a sign, no word: no slot), 2:8's first two words, and a slot of no
        // ayah (a basmala's) put on the line to be passed over.
        let at = |x: f32, loc: Loc| (loc, Rect::from_min_size(pos2(x, 0.0), vec2(50.0, 40.0)), 28.0, 20.0);
        let words = vec![at(300.0, (2, 7, 3)), at(240.0, (2, 7, 4)), at(120.0, (2, 8, 1)), at(60.0, (2, 8, 2)), at(0.0, (3, 0, 1))];
        let lit = |light: &Light| light.words.iter().filter(|w| w.2 > 0.0).map(|w| w.0).collect::<Vec<_>>();
        let mut light = Light::default();
        light.aim(&words, Some(pos2(265.0, 20.0)), false, None, 1);
        assert_eq!(lit(&light), [(2, 7, 4), (2, 7, 3), (2, 8, 1)]);
        light.aim(&words, None, false, Some(((2, 8, 2), 1.0, 9)), 2);
        assert_eq!(lit(&light), [(2, 7, 4), (2, 8, 1), (2, 8, 2)], "behind it, the end of 2:7 passed over");
        light.aim(&words, Some(pos2(85.0, 20.0)), false, None, 2);
        assert_eq!(lit(&light), [(2, 7, 4), (2, 8, 1), (2, 8, 2)], "no word of no ayah");
    }

    #[test]
    fn a_resting_mouse_keeps_its_word_while_the_page_scrolls_under_it() {
        let (words, mut light) = (page(), Light::default());
        let lit = |light: &Light| light.words.iter().filter(|w| w.2 > 0.0).map(|w| w.0.2).collect::<Vec<_>>();
        light.aim(&words, Some(pos2(200.0, 10.0)), false, None, 0);
        assert_eq!(lit(&light), [2]);
        // The page up a line: word 6 is under the mouse now, and is not lit; word 2 stays lit where it went.
        let up: Vec<Slot> = words.iter().map(|w| (w.0, w.1.translate(vec2(0.0, -40.0)), w.2 - 40.0, w.3)).collect();
        assert!(!light.aim(&up, Some(pos2(200.0, 10.0)), false, None, 0));
        assert_eq!(lit(&light), [2]);
        // Dragged (the page with it): still word 2. Moved: the word under it.
        assert!(!light.aim(&up, Some(pos2(200.0, 30.0)), true, None, 0));
        assert!(light.aim(&up, Some(pos2(201.0, 30.0)), false, None, 0));
        assert_eq!(lit(&light), [6]);
        // Gone and back: the word it comes back over.
        light.aim(&up, None, false, None, 0);
        light.aim(&up, Some(pos2(201.0, 30.0)), false, None, 0);
        assert_eq!(lit(&light), [6]);
    }

    #[test]
    fn a_word_the_voice_left_goes_out_at_the_pace_of_any_other() {
        // The voice on 6, then 7, then back on 6: 7 is not taken back at once, it goes out over LIGHT_OUT.
        let (words, mut light) = (page(), Light::default());
        light.aim(&words, None, false, Some(((2, 7, 6), 1.0, 9)), 0);
        light.advance(LIGHT_IN);
        light.aim(&words, None, false, Some(((2, 7, 7), 1.0, 9)), 0);
        light.advance(LIGHT_IN);
        light.aim(&words, None, false, Some(((2, 7, 6), 1.0, 9)), 0);
        light.advance(LIGHT_OUT / 2.0);
        assert!((light.level((2, 7, 7)) - 0.5).abs() < 1e-5 && light.level((2, 7, 6)) == 1.0);
    }

    #[test]
    fn a_stall_moves_a_fade_one_step_at_the_most() {
        let (ctx, words, mut light) = (egui::Context::default(), page(), Light::default());
        let frame = |t: f64, light: &mut Light| {
            let mut out = ctx.run_pass(egui::RawInput { time: Some(t), ..Default::default() }, |ctx| light.step(ctx, true));
            out.textures_delta.clear();
        };
        frame(0.0, &mut light);
        light.aim(&words, Some(pos2(265.0, 20.0)), false, None, 0);
        frame(0.01, &mut light);
        frame(2.0, &mut light);
        // (A frame's step before it, then one of MAX_STEP: not whole.)
        let level = light.level((2, 7, 1));
        assert!(level > MAX_STEP / LIGHT_IN && level < 0.9, "{level}");
    }

    #[test]
    fn frames_are_asked_for_only_while_a_word_fades() {
        let (ctx, words, mut light) = (egui::Context::default(), page(), Light::default());
        let frame = |t: f64, light: &mut Light, on: bool| {
            let mut out = ctx.run_pass(egui::RawInput { time: Some(t), ..Default::default() }, |ctx| light.step(ctx, on));
            out.textures_delta.clear();
            out.viewport_output[&egui::ViewportId::ROOT].repaint_delay.as_secs_f64()
        };
        // (egui asks for a frame or two after the first.)
        frame(0.0, &mut light, true);
        frame(0.01, &mut light, true);
        assert!(frame(0.02, &mut light, true) > 1e6, "nothing lit");
        light.aim(&words, Some(pos2(265.0, 20.0)), false, None, 0);
        assert_eq!(frame(0.05, &mut light, true), 0.0, "fading in");
        frame(0.15, &mut light, true);
        frame(0.25, &mut light, true);
        assert!(frame(0.3, &mut light, true) > 1e6, "lit: at rest");
        // Off: it goes out (asking a frame a thirtieth of a second on), then rests.
        assert!((frame(0.4, &mut light, false) - 1.0 / 30.0).abs() < 1e-3);
        for k in 5..12 {
            frame(f64::from(k) / 10.0, &mut light, false);
        }
        assert!(frame(1.2, &mut light, false) > 1e6 && light.words.is_empty());
    }
}
