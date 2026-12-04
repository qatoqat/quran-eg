//! The header, kept to the width of the content column: the app's name on the
//! left; in the middle the view's title, or the search box while searching; on
//! the right memorizing and its flashlight (one capsule, always there), the
//! search button, the Surah | Juz | Page toggle and the settings button (and on
//! the desktop, left of them, Listen, Record and Replay).

use egui::{Align, FontId, Layout, Rect, Sense, Stroke, Ui, UiBuilder, pos2, vec2};
use quran_core::view::{Location, Mode, View};

use crate::kit::{self, Icon, Mic, Play};
use crate::reader::Env;
use crate::search::{Go, SearchBox};
use crate::theme::Colors;

pub const HEIGHT: f32 = 51.0;

pub enum HeaderAction {
    Open(Location),
    /// Show the search results for a query.
    Results(String),
    ToggleSettings,
    /// Start or stop recording the recitation (for training the voice pointer).
    ToggleRecord,
    /// Start or stop following the recitation with the voice pointer.
    ToggleListen,
    /// Hide the mushaf's words to recite them from memory, or show them again.
    ToggleHifz,
    /// Memorizing, light the words under the mouse and the voice pointer, or stop.
    ToggleLight,
    /// Replay the last recording with the voice pointer following it, or stop (or call off) the replay.
    ToggleReplay,
}

/// What the header shows.
pub struct HeaderInput {
    pub content_width: f32,
    pub title: Option<String>,
    /// The mode of the view on screen (none for search results).
    pub mode: Option<Mode>,
    /// Where each of the toggle's buttons leads, and its tooltip.
    pub targets: [(Location, String); 3],
    pub settings_open: bool,
    /// Recording: seconds so far and the word it started at.
    pub recording: Option<(f32, String)>,
    pub listening: Option<Listening>,
    /// Memorizing: the words are hidden.
    pub hifz: bool,
    /// Memorizing's flashlight is on.
    pub light: bool,
    pub replay: Option<Replaying>,
}

/// The replay of the last recording, as its button shows it (desktop only).
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub enum Replaying {
    /// Its listener starting: the spinner this far (0..1) through its turn.
    Starting(f32),
    /// Seconds played of the recording's.
    Playing { at: f32, of: f32 },
}

/// `m:ss`.
pub fn clock(secs: f32) -> String {
    let secs = secs.max(0.0) as u32;
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// Listening: what the listener hears, and how its microphone does.
pub struct Listening {
    pub summary: String,
    pub mic: Mic,
    /// The microphone's level or trouble, and its name, for the tooltip.
    pub mic_line: Option<String>,
}

/// The Listen button's tooltip while listening: room for its usual lines (longer ones wrap), and
/// narrow enough to sit right of the button from the default window width up.
const LISTEN_TIP_WIDTH: f32 = 360.0;

pub fn show(ui: &mut Ui, env: &mut Env<'_>, search: &mut SearchBox, input: HeaderInput) -> Option<HeaderAction> {
    let colors = env.colors;
    let bar = ui.max_rect();
    ui.painter().rect_filled(bar, 0, colors.card);
    ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1.0, colors.border));
    let width = input.content_width.min(bar.width()) - 2.0 * crate::reader::COLUMN_PAD;
    let inner = Rect::from_center_size(bar.center(), vec2(width.max(100.0), bar.height()));
    let mut action = None;

    // Left: the app's name, leading to the surah list.
    let mut left = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::left_to_right(Align::Center)));
    let name = kit::galley(&left, "The Noble Quran", 16.0, colors.fg, f32::INFINITY);
    let (rect, brand) = left.allocate_exact_size(name.size(), Sense::click());
    left.painter().galley(rect.min, name, colors.fg);
    if brand.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        action = Some(HeaderAction::Open(View::SurahList.at(None)));
    }

    // Right: settings, the toggle, search (laid out from the right).
    let mut right = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::right_to_left(Align::Center)));
    right.spacing_mut().item_spacing.x = 9.6;
    if kit::icon_button(&mut right, colors, Icon::Settings, input.settings_open).clicked() {
        action = Some(HeaderAction::ToggleSettings);
    }
    if let Some(to) = toggle(&mut right, colors, input.mode, &input.targets) {
        action = Some(HeaderAction::Open(to));
    }
    if kit::icon_button(&mut right, colors, Icon::Search, search.open).clicked() {
        search.toggle();
    }
    let tip = if input.hifz {
        "Show the words again"
    } else {
        "Memorize: hide the words but for the ayahs' ends and the pause marks (click a word to see it)"
    };
    // Memorizing and its flashlight (left of it) in a capsule, the flashlight faint while not memorizing: turning
    // memorizing on or off moves nothing.
    let light_tip = match (input.hifz, input.light) {
        (false, _) => "Flashlight: works while memorizing (the lines button)",
        (true, true) => "Flashlight off",
        (true, false) if cfg!(target_arch = "wasm32") => "Flashlight: show the words under the mouse",
        (true, false) => "Flashlight: show the words under the mouse, and the words read as the voice pointer hears them",
    };
    let [light, hifz] = kit::icon_segments(&mut right, colors, [(Icon::Light, input.light, input.hifz), (Icon::Hifz, input.hifz, true)]);
    if light.on_hover_text(light_tip).clicked() {
        action = Some(HeaderAction::ToggleLight);
    }
    if hifz.on_hover_text(tip).clicked() {
        action = Some(HeaderAction::ToggleHifz);
    }
    // The microphone is the desktop app's (the web build has neither button).
    if cfg!(not(target_arch = "wasm32")) {
        let mic = input.listening.as_ref().map_or(Mic::Off, |l| l.mic);
        let button = kit::icon_button(&mut right, colors, Icon::Listen(mic), input.listening.is_some());
        let button = match &input.listening {
            Some(Listening { summary, mic_line, .. }) => {
                let tip = mic_line.as_ref().map_or(format!("Stop listening ({summary})"), |line| format!("Stop listening ({summary})\n{line}"));
                // The same width whatever it says: egui puts a tooltip on the side of the button where
                // its last size fits, so one whose numbers change would jump from side to side.
                button.on_hover_ui(|ui| {
                    ui.set_width(LISTEN_TIP_WIDTH);
                    ui.label(tip);
                })
            }
            None => button.on_hover_text("Follow your recitation: a pointer on the letter being read (quran-voice's listener)"),
        };
        if button.clicked() {
            action = Some(HeaderAction::ToggleListen);
        }
        let tip = match &input.recording {
            Some((secs, from)) => format!("Stop recording ({:.0}:{:02.0}, from {from})", (secs / 60.0).floor(), secs % 60.0),
            None => "Record your recitation from the top line, to train the voice pointer on your voice".into(),
        };
        if kit::icon_button(&mut right, colors, Icon::Record, input.recording.is_some()).on_hover_text(tip).clicked() {
            action = Some(HeaderAction::ToggleRecord);
        }
        let (play, tip) = match input.replay {
            None => (Play::Idle, "Replay your last recording, the voice pointer following it".to_string()),
            Some(Replaying::Starting(turn)) => (Play::Starting(turn), "Cancel the replay (its listener is starting)".into()),
            Some(Replaying::Playing { at, of }) => (Play::Playing, format!("Stop the replay ({} of {})", clock(at), clock(of))),
        };
        if kit::icon_button(&mut right, colors, Icon::Replay(play), input.replay.is_some()).on_hover_text(tip).clicked() {
            action = Some(HeaderAction::ToggleReplay);
        }
    }
    let tools_left = right.min_rect().left();
    let brand_right = left.min_rect().right();

    // Middle: what is being read, or the search box while searching.
    if search.open {
        // Centred like the title, as wide as the narrower side allows.
        let centre = inner.center().x;
        let half = (centre - brand_right).min(tools_left - centre) - 16.0;
        let field = Rect::from_center_size(inner.center(), vec2((2.0 * half).clamp(80.0, 352.0), 32.0));
        match search.ui(ui, env, field) {
            Some(Go::To(to)) => action = Some(HeaderAction::Open(to)),
            Some(Go::Results(query)) => action = Some(HeaderAction::Results(query)),
            None => {}
        }
    } else if let Some(title) = &input.title {
        // Centred in the header when there is room between the name and the
        // tools, else in that room, cut short with an ellipsis if need be.
        let room = egui::Rangef::new(brand_right + 16.0, tools_left - 16.0);
        if room.span() > 24.0 {
            let mut job = egui::text::LayoutJob::simple_singleline(title.clone(), FontId::proportional(16.8), colors.fg);
            job.wrap = egui::text::TextWrapping { max_width: room.span(), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
            let text = ui.painter().layout_job(job);
            let half = text.size().x / 2.0;
            let centre = inner.center().x.clamp(room.min + half, (room.max - half).max(room.min + half));
            ui.painter().galley(pos2(centre - half, inner.center().y - text.size().y / 2.0), text, colors.fg);
        }
    }
    action
}

/// Surah | Juz | Page: the current mode's button is filled; the hovered one
/// says where it leads, in a tooltip under the toggle.
fn toggle(ui: &mut Ui, colors: &Colors, mode: Option<Mode>, targets: &[(Location, String); 3]) -> Option<Location> {
    let on = mode.and_then(|mode| Mode::ALL.iter().position(|m| *m == mode));
    let toggle = kit::segments(ui, colors, &Mode::ALL.map(|m| m.label()), on);
    if let Some(i) = toggle.hovered() {
        kit::tip(ui.ctx(), colors, toggle.rect, &[(&targets[i].1, false)], true);
    }
    toggle.clicked().map(|i| targets[i].0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The header drawn with memorizing `hifz` and a title, and a click at `click` (pressed one frame, let go the next):
    /// the capsules (memorizing's, Surah | Juz | Page), where the title is, and what was clicked.
    fn header(hifz: bool, click: Option<egui::Pos2>) -> (Vec<Rect>, Option<Rect>, Option<HeaderAction>) {
        let (ctx, settings) = (egui::Context::default(), quran_core::settings::Settings::default());
        let colors = Colors::of(&settings, false);
        let mut fonts = crate::fonts::FontStore::new(&ctx, Vec::new(), None);
        let client = quran_core::api::Client::new("http://127.0.0.1:9");
        let (mut search, mut capsules, mut title, mut action) = (SearchBox::default(), Vec::new(), None, None);
        let at = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let events = [vec![], click.map_or_else(Vec::new, |p| vec![egui::Event::PointerMoved(p), at(p, true)]), click.map_or_else(Vec::new, |p| vec![at(p, false)])];
        for events in events {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, HEIGHT))), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                let mut env = Env { settings: &settings, colors: &colors, fonts: &mut fonts, chapters: &[], juzs: &[], client: &client, bismillah: None, lens: None };
                let targets = std::array::from_fn(|_| (View::SurahList.at(None), String::new()));
                let input = HeaderInput {
                    content_width: 1000.0,
                    title: Some("Al-Baqarah 2:255".into()),
                    mode: None,
                    targets,
                    settings_open: false,
                    recording: None,
                    listening: None,
                    hifz,
                    light: false,
                    replay: None,
                };
                action = action.take().or(show(ui, &mut env, &mut search, input));
            });
            out.textures_delta.clear();
            capsules = out.shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.corner_radius == egui::CornerRadius::same(255) && r.fill == colors.bg && r.stroke.width == 1.0 => Some(r.rect),
                _ => None,
            }).collect::<Vec<_>>();
            capsules.sort_by(|a, b| a.left().total_cmp(&b.left()));
            title = out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "Al-Baqarah 2:255" => Some(Rect::from_min_size(t.pos, t.galley.size())),
                _ => None,
            });
        }
        (capsules, title, action)
    }

    #[test]
    fn the_flashlight_sits_by_memorizing_and_turning_it_on_moves_nothing() {
        let (off, title_off, _) = header(false, None);
        let (on, title_on, _) = header(true, None);
        assert!(off.len() == 2 && off == on && title_off.is_some() && title_off == title_on, "{off:?} {on:?} {title_off:?} {title_on:?}");
        // Memorizing's is the left one (left of the search button and Surah | Juz | Page): the flashlight its left half,
        // memorizing its right.
        let pair = off[0];
        let (left, right) = (pair.left_center() + vec2(pair.width() / 4.0, 0.0), pair.right_center() - vec2(pair.width() / 4.0, 0.0));
        assert!(matches!(header(true, Some(left)).2, Some(HeaderAction::ToggleLight)));
        assert!(matches!(header(true, Some(right)).2, Some(HeaderAction::ToggleHifz)));
        assert!(matches!(header(false, Some(right)).2, Some(HeaderAction::ToggleHifz)));
        assert!(header(false, Some(left)).2.is_none(), "the flashlight waits for memorizing");
    }

    #[test]
    fn the_clock_reads_minutes_and_seconds() {
        let clock = super::clock;
        assert_eq!([clock(0.0), clock(59.9), clock(61.0), clock(-3.0), clock(3725.0)], ["0:00", "0:59", "1:01", "0:00", "62:05"]);
    }
}
