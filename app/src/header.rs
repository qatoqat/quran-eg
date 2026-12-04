//! The header, kept to the width of the content column: on the left the view's title (the app's
//! name on the lists), or the search box while searching; on the right the search button, then
//! (on the desktop) Replay, Record, Listen, the memorizing button, the Surah | Juz | Page toggle and the settings button.

use egui::{Align, FontId, Layout, Rect, Sense, Stroke, Ui, UiBuilder, pos2, vec2};
use quran_core::view::{Location, Mode, View};

use crate::kit::{self, Icon, Mic, Play};
use crate::reader::Env;
use crate::search::{Go, SearchBox};
use crate::theme::Colors;

pub const HEIGHT: f32 = 51.0;

const BRAND: &str = "The Noble Quran";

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
    /// Replay the last recording with the voice pointer following it, or stop (or call off) the replay.
    ToggleReplay,
}

/// What the header shows.
pub struct HeaderInput {
    pub content_width: f32,
    /// The title (or a status line) for the left; none shows the app's name.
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
    pub replay: Option<Replaying>,
    /// There is a recording to replay (the button shows only then, or while replaying).
    pub can_replay: bool,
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

    // Right: settings, the toggle, search (laid out from the right).
    let mut right = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::right_to_left(Align::Center)));
    right.spacing_mut().item_spacing.x = 9.6;
    if kit::icon_button(&mut right, colors, Icon::Settings, input.settings_open).clicked() {
        action = Some(HeaderAction::ToggleSettings);
    }
    if let Some(to) = toggle(&mut right, colors, input.mode, &input.targets) {
        action = Some(HeaderAction::Open(to));
    }
    let tip = if input.hifz {
        "Show the words again"
    } else {
        "Memorize: hide the words but for the ayahs' ends and the pause marks (click a word to see it)"
    };
    if kit::icon_button(&mut right, colors, Icon::Hifz, input.hifz).on_hover_text(tip).clicked() {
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
        if input.can_replay {
            let (play, tip) = match input.replay {
                None => (Play::Idle, "Replay your last recording, the voice pointer following it".to_string()),
                Some(Replaying::Starting(turn)) => (Play::Starting(turn), "Cancel the replay (its listener is starting)".into()),
                Some(Replaying::Playing { at, of }) => (Play::Playing, format!("Stop the replay ({} of {})", clock(at), clock(of))),
            };
            if kit::icon_button(&mut right, colors, Icon::Replay(play), input.replay.is_some()).on_hover_text(tip).clicked() {
                action = Some(HeaderAction::ToggleReplay);
            }
        }
        if kit::icon_button(&mut right, colors, Icon::Search, search.open).clicked() {
            search.toggle();
        }
    }
    let tools_left = right.min_rect().left();

    // Left: the view's title (the app's name on the lists), leading to the surah list; the search box
    // takes its place while searching, growing from the left.
    let room = (tools_left - 16.0 - inner.left()).max(0.0);
    if search.open {
        let field = Rect::from_min_size(pos2(inner.left(), inner.center().y - 16.0), vec2(room.clamp(80.0, 352.0), 32.0));
        match search.ui(ui, env, field) {
            Some(Go::To(to)) => action = Some(HeaderAction::Open(to)),
            Some(Go::Results(query)) => action = Some(HeaderAction::Results(query)),
            None => {}
        }
    } else if room > 24.0 {
        let title = input.title.as_deref().unwrap_or(BRAND);
        let mut job = egui::text::LayoutJob::simple_singleline(title.to_owned(), FontId::proportional(16.0), colors.fg);
        job.wrap = egui::text::TextWrapping { max_width: room, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
        let text = ui.painter().layout_job(job);
        let rect = Rect::from_min_size(pos2(inner.left(), inner.center().y - text.size().y / 2.0), text.size());
        let brand = ui.interact(rect, ui.make_persistent_id("brand"), Sense::click());
        ui.painter().galley(rect.min, text, colors.fg);
        if brand.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            action = Some(HeaderAction::Open(View::SurahList.at(None)));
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
    #[test]
    fn the_clock_reads_minutes_and_seconds() {
        let clock = super::clock;
        assert_eq!([clock(0.0), clock(59.9), clock(61.0), clock(-3.0), clock(3725.0)], ["0:00", "0:59", "1:01", "0:00", "62:05"]);
    }
}
