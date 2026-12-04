//! Look-alike ayahs on real mushaf pages, the reader stopping and moving the view in a silence first: the far place's
//! toast is what it is after any move of theirs (a countdown, or "Sounds like" waiting for them), never a going there
//! at once.

use quran_core::reference::{page_of, verses_in, verses_on_page, words_in};

use super::super::super::link::Loc;
use super::super::super::skipped::step;
use super::*;

const PAGE: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 1100.0));

fn words(s: u16, a: u16) -> i64 {
    words_in(s, a).unwrap() as i64
}

/// Word `loc`'s index in the whole Quran.
fn index(loc: Loc) -> u32 {
    let before: i64 = (1..loc.0).flat_map(|s| (1..=verses_in(s).unwrap()).map(move |a| words(s, a))).sum::<i64>() + (1..loc.1).map(|a| words(loc.0, a)).sum::<i64>();
    (before + i64::from(loc.2) - 1) as u32
}

/// Page `n`, eight words a line, its banners and basmalas included.
fn mushaf(n: u16) -> Vec<Slot> {
    let mut locs = Vec::new();
    for (s, span) in verses_on_page(n) {
        for a in span.from..=span.to {
            if a == 1 && s != 1 && s != 9 {
                locs.extend((1..=4).map(|w| (s, 0, w)));
            }
            locs.extend((1..=words(s, a) as u16).map(|w| (s, a, w)));
        }
    }
    (0..).zip(locs).map(|(k, loc): (u16, Loc)| {
        let rect = Rect::from_min_size(pos2(900.0 - 100.0 * f32::from(k % 8), 60.0 + 45.0 * f32::from(k / 8)), vec2(90.0, 40.0));
        (loc, rect, rect.top() + 30.0, 28.0)
    }).collect()
}

struct Reader {
    voice: Voice,
    news: std::sync::mpsc::Sender<Event>,
    ctx: egui::Context,
    settings: Settings,
    colors: Colors,
    page: u16,
    t: f64,
    /// Each frame's time, where the reader was taken, and the toast's line.
    log: Vec<(f64, Option<WordRef>, String)>,
}

impl Reader {
    fn new(marks: bool, page: u16) -> Reader {
        let (link, news) = Link::fake();
        let mut settings = Settings::default();
        settings.similar.enabled = marks;
        let colors = Colors::of(&quran_core::settings::Settings::default(), false);
        news.send(Event::Connected).unwrap();
        Reader { voice: Voice::with(link, "", false), news, ctx: egui::Context::default(), settings, colors, page, t: 0.0, log: Vec::new() }
    }

    /// A frame, the reader having turned to page `to` first.
    fn frame(&mut self, to: Option<u16>) {
        self.page = to.unwrap_or(self.page);
        let (t, slots, mut steer) = (self.t + FRAME, mushaf(self.page), None);
        let raw = egui::RawInput { time: Some(t), screen_rect: Some(PAGE), ..Default::default() };
        let mut output = self.ctx.run_pass(raw, |ctx| {
            self.voice.poll(ctx, &self.settings);
            steer = Some(self.voice.frame(ctx, &self.settings, &self.colors, &[], &slots, PAGE, to.is_some()));
        });
        output.textures_delta.clear();
        let go = steer.unwrap().go_to;
        if let Some(g) = go {
            self.page = page_of(g.chapter, g.verse).unwrap();
        }
        let mut out = Vec::new();
        output.shapes.iter().for_each(|s| texts(&s.shape, &mut out));
        self.log.push((t, go, out.first().map(|t| t.0.clone()).unwrap_or_default()));
        self.t = t;
    }

    fn wait(&mut self, s: f64) {
        let until = self.t + s;
        while self.t + FRAME <= until + 1e-9 {
            self.frame(None);
        }
    }

    fn say(&self, loc: Loc, letter: u16, state: &str, alts: Vec<Loc>) {
        let h = Heard { loc, word: index(loc), letter, letters: 4, state: state.into(), conf: 0.97, speed: 8.2, t: 0.0, slid: None, alts, plan: None };
        self.news.send(Event::Heard(h)).unwrap();
    }

    /// Reads `n` words from `from`, two reports a word 0.32 s apart, each word weighed against the same word of ayah
    /// `like` when it is in ayah `of` (`(of, like)`).
    fn read(&mut self, from: Loc, n: i64, alts: Option<((u16, u16), (u16, u16))>) {
        self.news.send(Event::Voice { heard: Presence { present: true, quiet: false }, range: None, loud: None }).unwrap();
        for k in 0..n {
            let l = step(from, k).unwrap();
            let alts = alts.filter(|(of, _)| *of == (l.0, l.1)).map_or_else(Vec::new, |(_, like)| vec![(like.0, like.1, l.2)]);
            for letter in [0, 2] {
                self.say(l, letter, "Locked", alts.clone());
                self.wait(0.32);
            }
        }
    }

    /// Stops after `last` (paused there, the voice gone), turns to page `to` 3 s on, and waits 2 s more.
    fn stop_and_turn(&mut self, last: Loc, to: u16) {
        self.say(last, 3, "Paused", Vec::new());
        self.news.send(Event::Voice { heard: Presence { present: false, quiet: true }, range: None, loud: None }).unwrap();
        self.wait(3.0);
        self.frame(Some(to));
        self.wait(2.0);
    }

    /// From `from` on: when the reader was first taken somewhere, and whether a toast said `start` before that.
    fn went(&self, from: f64, start: &str) -> (Option<f64>, bool) {
        let log = self.log.iter().filter(|l| l.0 >= from);
        let went = log.clone().find(|l| l.1.is_some()).map(|l| l.0 - from);
        (went, log.take_while(|l| l.1.is_none()).any(|l| l.2.starts_with(start)))
    }
}

#[test]
fn a_look_alike_of_the_ayah_right_after_the_place_left_is_never_taken_at_once() {
    // The reader stops at the end of the ayah before one copy, turns to the other copy's page in the silence, and reads
    // it there; the listener takes the copy right after the place left (in order), weighing the one on screen, then
    // catches up. Before, it was taken at once (and the words in between marked skipped).
    for (next, screen) in [((56, 13), (56, 39)), ((56, 74), (56, 96)), ((26, 109), (26, 127)), ((56, 39), (56, 13)), ((26, 127), (26, 109)), ((55, 16), (55, 77))] {
        for marks in [false, true] {
            let start = (next.0, next.1 - 3);
            let mut r = Reader::new(marks, page_of(start.0, start.1).unwrap());
            r.read((start.0, start.1, 1), (0..3).map(|i| words(start.0, start.1 + i)).sum(), None);
            r.stop_and_turn((next.0, next.1 - 1, words(next.0, next.1 - 1) as u16), page_of(screen.0, screen.1).unwrap());
            let t0 = r.t;
            r.read((next.0, next.1, 1), words(next.0, next.1), Some((next, screen)));
            if screen.1 < verses_in(screen.0).unwrap() {
                r.read((screen.0, screen.1 + 1, 1), words(screen.0, screen.1 + 1), None);
            }
            r.wait(6.0);
            let (went, moving) = r.went(t0, "Moving to");
            assert!(went.is_none_or(|t| t >= 4.0 && moving), "{next:?} {screen:?} {marks}: {went:?}");
        }
    }
}

/// Pairs of one ayah in two places: the far copy the listener follows, and the copy on the reader's page.
const PAIRS: [((u16, u16), (u16, u16)); 8] = [
    ((26, 109), (26, 127)),
    ((56, 13), (56, 39)),
    ((56, 74), (56, 96)),
    ((36, 48), (67, 25)),
    ((67, 25), (36, 48)),
    ((77, 15), (77, 49)),
    ((54, 17), (54, 40)),
    ((55, 13), (55, 77)),
];

#[test]
fn a_stop_inside_a_look_alike_then_a_look_round_its_page_keeps_the_far_copy_sounding_alike() {
    // The reader stops at the third word of the copy on screen, moves the view in the silence (the page kept), and reads
    // on; the listener goes on in the far copy, weighing the screen copy or not. As without the move: "Sounds like",
    // waiting for the reader. Before, it was counted down to and taken.
    for (far, screen) in PAIRS.into_iter().filter(|p| words(p.1.0, p.1.1) >= 6) {
        for (marks, alts) in [(false, true), (false, false), (true, true), (true, false)] {
            let before = (screen.0, screen.1 - 1);
            let mut r = Reader::new(marks, page_of(before.0, before.1).unwrap());
            r.read((before.0, before.1, 1), words(before.0, before.1), None);
            r.frame(page_of(screen.0, screen.1));
            r.read((screen.0, screen.1, 1), 3, None);
            r.stop_and_turn((screen.0, screen.1, 3), r.page);
            let t0 = r.t;
            r.read((far.0, far.1, 4), words(far.0, far.1) - 3, alts.then_some((far, screen)));
            r.wait(8.0);
            let (went, sounds) = r.went(t0, "Sounds like");
            assert!(went.is_none() && sounds, "{far:?} {screen:?} {marks} {alts}: {went:?}");
        }
    }
}

#[test]
fn a_far_look_alike_read_on_in_order_with_no_move_waits_for_the_reader() {
    // The reader reads the ayah before the copy on screen and its first word; the listener goes on in the far copy in
    // order, weighing the screen copy: offered as a look-alike (or marked a slide into it), never taken there by itself.
    // (56:13 after 56:38 is taken there after a second, before as now.)
    for (far, screen) in PAIRS.into_iter().filter(|p| page_of(p.1.0, p.1.1 - 1) == page_of(p.1.0, p.1.1) && p.0 != (56, 13)) {
        for marks in [false, true] {
            let mut r = Reader::new(marks, page_of(screen.0, screen.1).unwrap());
            r.read((screen.0, screen.1 - 1, 1), words(screen.0, screen.1 - 1), None);
            r.read((screen.0, screen.1, 1), 1, None);
            let t0 = r.t;
            r.read((far.0, far.1, 2), words(far.0, far.1) - 1, Some((far, screen)));
            r.read((far.0, far.1 + 1, 1), words(far.0, far.1 + 1).min(5), Some(((far.0, far.1 + 1), (screen.0, screen.1 + 1))));
            r.wait(8.0);
            let (went, said) = r.went(t0, if marks { "Went into a similar ayah" } else { "Sounds like" });
            assert!(went.is_none() && said, "{far:?} {screen:?} {marks}: {went:?}");
        }
    }
}
