//! What surrounds the pages of a reader view: notices above them (integrity,
//! fonts), previous/next navigation, and the loading state below them.

use egui::{Align, Align2, Color32, CornerRadius, FontId, Id, LayerId, Layout, Order, Rect, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2};
use quran_core::fonts::FontSet;
use quran_core::lists::find_chapter;
use quran_core::reference;
use quran_core::util::short_list;
use quran_core::view::{Location, Neighbours, Position, View};

use super::{Env, Reader, Space};
use crate::kit::{self, Arrow, Notice, Pill};
use crate::theme::Colors;

/// The bubble fades in over this long (seconds) when the reader starts scrolling...
const BUBBLE_IN: f64 = 0.12;
/// ...stays this long after the scrolling stops...
const BUBBLE_STAY: f64 = 0.7;
/// ...and fades out over this long.
const BUBBLE_OUT: f64 = 0.25;

/// Where the view is, said beside the scroll bar's thumb while the reader scrolls.
pub struct Bubble {
    /// How far the reader had scrolled (`Reader::travel`) when last seen.
    travel: f32,
    /// When this bout of scrolling started, and when the view last moved.
    since: f64,
    moved: f64,
    /// What it says (nothing while the page is not known), and for which place.
    text: Option<(Position, Option<String>)>,
}

impl Default for Bubble {
    /// Not shown until the reader scrolls.
    fn default() -> Self {
        Self { travel: 0.0, since: f64::NEG_INFINITY, moved: f64::NEG_INFINITY, text: None }
    }
}

impl Bubble {
    /// How opaque it is at `now`: fading in from `since`, whole while the view moves, gone a while after.
    pub fn opacity(since: f64, moved: f64, now: f64) -> f32 {
        let shown = ((now - since) / BUBBLE_IN).clamp(0.0, 1.0);
        let going = (1.0 - (now - moved - BUBBLE_STAY) / BUBBLE_OUT).clamp(0.0, 1.0);
        (shown.min(going)) as f32
    }
}

/// "23": the page a place is on, as the bubble says it; nothing while the page is not known.
pub fn where_text(at: &Position) -> Option<String> {
    (at.page > 0).then(|| at.page.to_string())
}

/// A child `Ui` for a column of widgets starting at `top`, clipped to `area`.
fn section(ui: &mut Ui, space: Space, top: f32) -> Ui {
    let Space { area, column } = space;
    let rect = Rect::from_min_size(pos2(column.left(), top), vec2(column.width(), 100_000.0));
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Min)));
    child.set_clip_rect(area);
    child.spacing_mut().item_spacing = vec2(8.0, 8.0);
    child
}

fn text(ui: &mut Ui, text: &str, size: f32, color: egui::Color32) {
    ui.label(egui::RichText::new(text).size(size).color(color));
}

/// Next | middle | previous: the Quran reads right to left, so "next" is on the
/// left and "previous" on the right, each with an arrow pointing the way it leads.
fn nav(ui: &mut Ui, colors: &Colors, neighbours: &Neighbours, open: &mut Option<Location>) {
    let high = kit::pill_size(ui, "Next", Pill::Outline, Arrow::Left).y;
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), high), egui::Sense::hover());
    let parts = [
        (&neighbours.next, "Next: ", Arrow::Left, Align::Min),
        (&neighbours.middle, "", Arrow::None, Align::Center),
        (&neighbours.prev, "Previous: ", Arrow::Right, Align::Max),
    ];
    for (link, prefix, arrow, side) in parts {
        let Some((to, name)) = link else { continue };
        let label = format!("{prefix}{name}");
        let size = kit::pill_size(ui, &label, Pill::Outline, arrow);
        let rect = Align2([side, Align::Center]).align_size_within_rect(size, row);
        ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
            if kit::arrow_pill(ui, colors, &label, Pill::Outline, arrow).clicked() {
                *open = Some(to.at(None));
            }
        });
    }
}

impl Reader {
    fn set_chrome_height(ui: &Ui, measured: f32, height: &mut f32) -> f32 {
        let change = measured - *height;
        if change.abs() > 0.5 {
            *height = measured;
            ui.ctx().request_repaint();
            return change;
        }
        0.0
    }

    pub(super) fn top_chrome(
        &mut self,
        ui: &mut Ui,
        env: &mut Env<'_>,
        space: Space,
        top: f32,
        open: &mut Option<Location>,
    ) {
        let colors = env.colors;
        let mut reload = false;
        let mut ui = section(ui, space, top);
        ui.add_space(16.0);

        if let Some((shown, total)) = self.feed.short_by().filter(|_| !self.loading() && self.error.is_none()) {
            kit::notice(&mut ui, colors, Notice::Warning, |ui| {
                ui.label(format!("Only {shown} of {total} verses were loaded; some verses may be missing."));
                reload |= kit::link(ui, colors, "Reload", 14.0).clicked();
            });
        }
        if !self.notice.0.is_empty() {
            kit::notice(&mut ui, colors, Notice::Warning, |ui| {
                for line in &self.notice.0 {
                    ui.label(line);
                }
                if self.notice.1 {
                    reload |= kit::link(ui, colors, "Reload", 14.0).clicked();
                }
            });
        }
        let failed = env.fonts.failed_pages(FontSet::of(env.settings.mushaf_font));
        let no_text = env.fonts.fallback_failed();
        if !failed.is_empty() || no_text {
            kit::notice(&mut ui, colors, Notice::Warning, |ui| {
                if !failed.is_empty() {
                    let s = if failed.len() == 1 { "" } else { "s" };
                    let instead = if no_text { "" } else { "; showing the standard Uthmani text there instead" };
                    ui.label(format!("The mushaf font could not be loaded for page{s} {}{instead}.", short_list(&failed, 10)));
                }
                if no_text {
                    ui.label("The text font could not be loaded either: words without their page font are shown as empty boxes.");
                }
                if kit::link(ui, colors, "Retry", 14.0).clicked() {
                    env.fonts.retry_failed();
                    // Line widths measured with the fallback text no longer count.
                    self.blocks.iter_mut().for_each(|b| b.natural = None);
                }
            });
        }

        // The surah's name is on its banner inside the page; a range that starts
        // later has no banner, so it is named here.
        if let View::Surah { chapter, span: Some(span) } = self.view {
            let name = find_chapter(env.chapters, chapter).map_or(format!("Surah {chapter}"), |c| c.name_simple.clone());
            let count = reference::verses_in(chapter).unwrap_or(span.to);
            let verses = if span.is_single() {
                format!("Verse {}", span.from)
            } else {
                format!("Verses {}–{}", span.from, span.to)
            };
            ui.horizontal(|ui| {
                text(ui, &format!("{name} · {verses} of {count} ·"), 14.4, colors.muted);
                if kit::link(ui, colors, "Read the full surah", 14.4).clicked() {
                    *open = Some(View::surah(chapter).at(None));
                }
            });
        }
        if matches!(self.view, View::Page(_) | View::Juz(_)) {
            nav(&mut ui, colors, &Neighbours::of(&self.view, env.chapters), open);
        }
        ui.add_space(4.0);

        let change = Self::set_chrome_height(&ui, ui.min_rect().height(), &mut self.top_height);
        // The pages moved by that much; stay on the line being read.
        if self.scroll > self.top_height - change {
            self.scroll += change;
        }
        if reload {
            self.reload(ui.ctx(), env);
        }
    }

    /// While the reader scrolls (and a moment after), where the view is, in a bubble left of the scroll bar's
    /// `thumb`, level with it.
    pub(super) fn where_bubble(&mut self, ctx: &egui::Context, env: &Env<'_>, thumb: Option<Rect>, area: Rect) {
        let now = ctx.input(|i| i.time);
        let bubble = &mut self.bubble;
        if self.travel != bubble.travel {
            // Only scrolling fast shows it: too fast for the pages to be drawn (see `Pace`).
            if self.pace.wait(now).is_some() {
                // Moving again after it had gone: a new bout.
                if Bubble::opacity(bubble.since, bubble.moved, now) <= 0.0 {
                    bubble.since = now;
                }
                bubble.moved = now;
            }
            bubble.travel = self.travel;
        }
        let opacity = Bubble::opacity(bubble.since, bubble.moved, now);
        let (Some(thumb), Some(at)) = (thumb, self.position) else { return };
        if opacity <= 0.0 {
            return;
        }
        // Fading in, staying, or fading out: a frame when it next changes.
        let next = if now - bubble.moved < BUBBLE_STAY { BUBBLE_STAY - (now - bubble.moved) } else { 0.0 };
        ctx.request_repaint_after_secs(if opacity < 1.0 { 0.0 } else { next as f32 });
        if bubble.text.as_ref().is_none_or(|(p, _)| *p != at) {
            bubble.text = Some((at, where_text(&at)));
        }
        let Some((_, Some(text))) = &bubble.text else { return };
        // A pill like the header's chosen Surah | Juz | Page segment: its font, its padding, the accent.
        let colors = env.colors;
        let (font, pad) = kit::segment_metrics();
        let mut painter = ctx.layer_painter(LayerId::new(Order::Foreground, Id::unique("reader-where")));
        painter.set_opacity(opacity);
        let galley = painter.layout_no_wrap(text.clone(), FontId::proportional(font), colors.on_accent);
        let size = galley.size() + 2.0 * pad;
        let y = thumb.center().y.clamp(area.top() + size.y / 2.0 + 4.0, area.bottom() - size.y / 2.0 - 4.0);
        let rect = Rect::from_center_size(pos2(thumb.left() - 10.0 - size.x / 2.0, y), size);
        let radius = CornerRadius::same(255);
        let shadow = egui::Shadow { offset: [0, 2], blur: 10, spread: 0, color: Color32::from_black_alpha(36) };
        painter.add(shadow.as_shape(rect, radius));
        painter.rect(rect, radius, colors.accent, Stroke::new(1.0, colors.accent), StrokeKind::Inside);
        painter.galley(rect.center() - galley.size() / 2.0, galley, colors.on_accent);
    }

    pub(super) fn bottom_chrome(
        &mut self,
        ui: &mut Ui,
        env: &mut Env<'_>,
        space: Space,
        top: f32,
        open: &mut Option<Location>,
    ) {
        let colors = env.colors;
        let mut ui = section(ui, space, top);
        ui.add_space(8.0);
        let centred = Layout::top_down(Align::Center);
        let mut more = false;
        if let Some(message) = self.error.clone() {
            kit::notice(&mut ui, colors, Notice::Error, |ui| ui.label(format!("Could not load verses: {message}")));
            ui.with_layout(centred, |ui| more = kit::pill(ui, colors, "Try again", Pill::Primary).clicked());
        } else if self.loading() {
            ui.with_layout(centred, |ui| {
                ui.add_space(24.0);
                text(ui, "Loading…", 16.0, colors.muted);
                ui.add_space(24.0);
            });
        } else if !self.feed.complete() {
            ui.with_layout(centred, |ui| {
                if let Some(total) = self.feed.total {
                    text(ui, &format!("{} of {total} verses", self.feed.verses.len()), 14.4, colors.muted);
                }
                more = kit::pill(ui, colors, "Load more", Pill::Primary).clicked();
            });
        } else if self.feed.verses.is_empty() {
            ui.with_layout(centred, |ui| {
                ui.add_space(24.0);
                text(ui, "No verses found.", 14.4, colors.muted);
            });
        }
        ui.add_space(12.0);
        nav(&mut ui, colors, &Neighbours::of(&self.view, env.chapters), open);
        ui.with_layout(centred, |ui| {
            ui.add_space(40.0);
            text(ui, "Text, translations and data from the Quran.com API.", 13.6, colors.muted);
            ui.add_space(28.0);
        });
        Self::set_chrome_height(&ui, ui.min_rect().height(), &mut self.bottom_height);
        if more {
            self.load_more(ui.ctx(), env.client);
        }
    }
}
