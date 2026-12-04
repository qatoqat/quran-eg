//! The voice pointer over a page the reader scrolls, frame by frame as the app draws it, with the listener's news.

use std::sync::mpsc::Sender;

use egui::{Pos2, Rect, pos2, vec2};
use quran_core::settings::Voice as Settings;
use quran_core::view::WordRef;

use super::super::link::{Event, Heard, Link};
use super::super::presence::Heard as Presence;
use super::super::{Steer, Voice};
use crate::reader::Slot;
use crate::theme::Colors;

const AREA: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(300.0, 400.0));
const FRAME: f64 = 1.0 / 30.0;

fn loc(k: u16) -> (u16, u16, u16) {
    (2, (k - 1) / 3 + 1, (k - 1) % 3 + 1)
}

/// The page: an ayah of three words a line, lines 40 tall in a 300 × 400 view scrolled down `dy`, from 2:1 on (word `k`
/// is 99 + `k` in the whole Quran); the words in view.
fn page(dy: f32) -> Vec<Slot> {
    (1..=150u16)
        .map(|k| {
            let y = 40.0 * f32::from((k - 1) / 3) - dy;
            (loc(k), Rect::from_min_size(pos2(200.0 - 60.0 * f32::from((k - 1) % 3), y), vec2(50.0, 40.0)), y + 28.0, 20.0)
        })
        .filter(|w| w.1.intersects(AREA.expand(20.0)))
        .collect()
}

struct Scene {
    voice: Voice,
    news: Sender<Event>,
    ctx: egui::Context,
    settings: Settings,
    colors: Colors,
    /// How far the view is scrolled, and the time of the last frame.
    dy: f32,
    t: f64,
}

/// What a frame did: what the reader was told, and the lines of the toast (and where each is).
struct Shown {
    steer: Steer,
    texts: Vec<(String, Pos2)>,
}

impl Shown {
    fn says(&self, start: &str) -> bool {
        self.texts.iter().any(|t| t.0.starts_with(start))
    }
}

fn texts(shape: &egui::Shape, out: &mut Vec<(String, Pos2)>) {
    match shape {
        egui::Shape::Text(t) => out.push((t.galley.text().to_owned(), t.pos + t.galley.size() / 2.0)),
        egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
        _ => {}
    }
}

impl Scene {
    /// Joined, the voice present, 2:3 read (on the third line, 104 down: in the band kept) until 2.2 s; `last`:
    /// the state the listener reports last there.
    fn read(last: &str) -> Scene {
        Scene::read_to(9, last, Settings::default())
    }

    /// As `read`, to its word `k` (7 to 9), with `settings`.
    fn read_to(k: u16, last: &str, settings: Settings) -> Scene {
        let (link, news) = Link::fake();
        let ctx = egui::Context::default();
        let colors = Colors::of(&quran_core::settings::Settings::default(), false);
        let mut s = Scene { voice: Voice::with(link, "", false), news, ctx, settings, colors, dy: 0.0, t: 0.0 };
        s.news.send(Event::Connected).unwrap();
        s.present(true);
        for (i, k) in [7, 7, 8, 8, 9, 9].into_iter().filter(|w| *w <= k).enumerate() {
            s.say(k, if i % 2 == 0 { 0 } else { 2 }, "Locked");
            s.until(0.3 + 0.32 * i as f64);
        }
        s.say(k, 3, last);
        s.until(2.2);
        s
    }

    fn say(&self, k: u16, letter: u16, state: &str) {
        self.say_as(k, letter, state, 0.97);
    }

    /// The listener's report of word `k`, sure of it by `conf`.
    fn say_as(&self, k: u16, letter: u16, state: &str, conf: f32) {
        let h = Heard { loc: loc(k), word: 99 + u32::from(k), letter, letters: 4, state: state.into(), conf, speed: 8.2, t: 0.0, slid: None, alts: Vec::new(), plan: None };
        self.news.send(Event::Heard(h)).unwrap();
    }

    fn present(&self, present: bool) {
        self.news.send(Event::Voice { heard: Presence { present, quiet: !present }, range: None, loud: None }).unwrap();
    }

    /// A frame at `t` with `input`, the reader having moved the view to `to` first; the scroll asked of the reader is
    /// made, as the page does.
    fn frame(&mut self, t: f64, to: Option<f32>, input: Vec<egui::Event>) -> Shown {
        self.dy = to.unwrap_or(self.dy);
        let (words, mut steer) = (page(self.dy), None);
        let raw = egui::RawInput { time: Some(t), events: input, screen_rect: Some(AREA), ..Default::default() };
        let mut output = self.ctx.run_pass(raw, |ctx| {
            self.voice.poll(ctx, &self.settings);
            steer = Some(self.voice.frame(ctx, &self.settings, &self.colors, &[], &words, AREA, to.is_some()));
        });
        output.textures_delta.clear();
        let steer = steer.unwrap();
        self.dy += steer.scroll;
        let mut out = Vec::new();
        output.shapes.iter().for_each(|s| texts(&s.shape, &mut out));
        self.t = t;
        Shown { steer, texts: out }
    }

    /// Frames on to `until`: what each did.
    fn until(&mut self, until: f64) -> Vec<(f64, Shown)> {
        let mut shown = Vec::new();
        while self.t + FRAME <= until + 1e-9 {
            let t = self.t + FRAME;
            shown.push((t, self.frame(t, None, Vec::new())));
        }
        shown
    }

    /// Clicks the toast's button `label` (over three frames, as a hand does).
    fn click(&mut self, label: &str) -> Shown {
        let at = self.frame(self.t + FRAME, None, Vec::new()).texts.into_iter().find(|t| t.0 == label).expect(label).1;
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        self.frame(self.t + FRAME, None, vec![egui::Event::PointerMoved(at)]);
        self.frame(self.t + FRAME, None, vec![button(true)]);
        self.frame(self.t + FRAME, None, vec![button(false)])
    }
}

/// Paused at the end of 2:3 and the voice gone (at 2.2 s): a silence from 4.2 s.
fn silence() -> Scene {
    let mut s = Scene::read("Paused");
    s.present(false);
    s.until(4.5);
    s
}

#[test]
fn a_scroll_in_a_silence_is_left_as_it_is_with_no_toast_while_the_place_read_is_in_view() {
    // The line read scrolled up out of the band kept (the dot about 34 down): before, it was scrolled back at once.
    let mut s = silence();
    s.frame(4.5 + FRAME, Some(70.0), Vec::new());
    let frames = s.until(10.5);
    assert!(frames.iter().all(|(_, f)| f.steer == Steer::default() && !f.says("Last read")), "{:?}", frames.iter().map(|f| f.1.steer.scroll).collect::<Vec<_>>());
    assert_eq!(s.dy, 70.0);
    // Scrolled on, the place read out of view: the toast after a moment, three quarters down, and the view stays.
    s.frame(10.5 + FRAME, Some(300.0), Vec::new());
    let frames = s.until(13.5);
    let first = frames.iter().find(|(_, f)| f.says("Last read")).map(|f| f.0);
    assert!(first.is_some_and(|t| (11.95..12.1).contains(&t)), "{first:?}");
    let (_, last) = frames.last().unwrap();
    let line = last.texts.iter().find(|t| t.0 == "Last read: 2:3").expect("its line");
    assert!((line.1.y - 300.0).abs() < 40.0, "{line:?}");
    assert!(frames.iter().all(|(_, f)| f.steer == Steer::default()) && s.dy == 300.0);
}

#[test]
fn going_back_from_the_toast_takes_the_reader_to_the_place_last_read_and_follows_again() {
    let mut s = silence();
    s.frame(4.5 + FRAME, Some(300.0), Vec::new());
    s.until(6.5);
    let shown = s.click("Go back");
    assert_eq!(shown.steer.go_to, Some(WordRef { chapter: 2, verse: 3, word: 3 }));
    assert!(!s.voice.free.holds());
    // There (the page's move: the line read high), it is kept in view again.
    s.dy = 70.0;
    let frames = s.until(s.t + 2.0);
    assert!(frames.iter().all(|(_, f)| !f.says("Last read")) && s.dy < 0.0, "{}", s.dy);
}

#[test]
fn a_dismissed_toast_stays_gone_until_the_reader_scrolls_again() {
    let mut s = silence();
    s.frame(4.5 + FRAME, Some(300.0), Vec::new());
    s.until(6.5);
    let shown = s.click("Dismiss");
    assert_eq!(shown.steer.go_to, None);
    assert!(s.until(s.t + 4.0).iter().all(|(_, f)| !f.says("Last read")) && s.dy == 300.0);
    s.frame(s.t + FRAME, Some(340.0), Vec::new());
    let t = s.t;
    let first = s.until(t + 3.0).into_iter().find(|(_, f)| f.says("Last read")).map(|f| f.0 - t);
    assert!(first.is_some_and(|after| (1.45..1.6).contains(&after)), "{first:?}");
}

#[test]
fn locked_last_and_scrolled_away_in_a_silence_counts_nothing_down() {
    // The listener's last report sure (Locked): before, a countdown to it showed and stayed at "now".
    let mut s = Scene::read("Locked");
    s.present(false);
    s.until(4.5);
    s.frame(4.5 + FRAME, Some(300.0), Vec::new());
    let frames = s.until(11.5);
    assert!(frames.iter().all(|(_, f)| !f.says("Moving") && f.steer == Steer::default()));
    assert!(frames.last().unwrap().1.says("Last read: 2:3"));
}

#[test]
fn a_scroll_while_reading_is_followed_as_before() {
    let mut s = Scene::read("Locked");
    let mut k = 10;
    let mut read_on = |s: &mut Scene, until: f64| {
        while s.t < until {
            s.say(k, 0, "Locked");
            k += 1;
            s.until(s.t + 0.64);
        }
    };
    read_on(&mut s, 3.0);
    s.frame(s.t + FRAME, Some(s.dy - 150.0), Vec::new());
    let (scrolled, until) = (s.dy, s.t + 1.5);
    read_on(&mut s, until);
    assert!(s.dy > scrolled + 40.0 && !s.voice.free.holds(), "{scrolled} → {}", s.dy);
}

#[test]
fn a_page_turned_on_to_where_the_reading_goes_on_shows_no_toast_and_reading_on_is_followed_there() {
    // The view begins at 2:4:1, the word after the place left: the next page, as the reader turns it in a pause.
    let mut s = silence();
    s.frame(4.5 + FRAME, Some(120.0), Vec::new());
    let frames = s.until(10.5);
    assert!(frames.iter().all(|(_, f)| f.steer == Steer::default() && !f.says("Last read")) && s.voice.free.holds());
    s.present(true);
    s.say(10, 0, "Locked");
    let frames = s.until(11.5);
    assert!(frames.iter().all(|(_, f)| f.steer.go_to.is_none() && !f.says("Last read")) && s.dy < 100.0, "{}", s.dy);
}

#[test]
fn the_place_last_read_is_where_the_reading_stopped_not_where_the_listener_drifted_in_the_pause() {
    // In the pause the listener reports the next ayah's third word, sure of it: before, the toast offered that.
    let mut s = silence();
    s.say(12, 0, "Locked");
    s.until(5.0);
    s.frame(5.0 + FRAME, Some(300.0), Vec::new());
    let frames = s.until(7.5);
    assert!(frames.last().unwrap().1.says("Last read: 2:3"));
    assert_eq!(s.click("Go back").steer.go_to, Some(WordRef { chapter: 2, verse: 3, word: 3 }));
}

#[test]
fn a_long_word_held_with_the_voice_present_is_no_silence() {
    // A madd held for 3 s (the listener on the same word, the voice present), and the reader scrolls: as while reading.
    let mut s = Scene::read("Locked");
    while s.t < 5.0 {
        s.say(9, 3, "Locked");
        let next = s.t + 0.32;
        s.until(next);
    }
    s.frame(s.t + FRAME, Some(300.0), Vec::new());
    let frames = s.until(7.0);
    assert!(!s.voice.free.holds() && frames.iter().all(|(_, f)| !f.says("Last read")));
}

mod alike;
mod breath;
mod read_on;
mod reciting;
