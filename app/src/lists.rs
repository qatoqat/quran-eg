//! The lists: all 114 surahs in a filterable grid, and the 30 ajzāʾ.

use std::collections::HashMap;
use std::sync::mpsc::Receiver;

use egui::{Color32, ColorImage, CornerRadius, FontId, Mesh, Rect, Sense, Shape, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, pos2, vec2};
use quran_core::api::{Chapter, Juz};
use quran_core::lists::{SURAH_GROUPS, chapter_matches, find_chapter, juz_of};
use quran_core::parse;
use quran_core::view::{Location, View};

use crate::glyphs::Palette;
use crate::juz_start::JuzStarts;
use crate::kit;
use crate::reader::{COLUMN_PAD, Env};
use crate::sheet::{self, Request, Sprite, Text};
use crate::task::{self, Poll};

const GAP: f32 = 12.0;
const CARD_MIN: f32 = 290.0;
/// Size of the Arabic surah names, in points.
const NAME_SIZE: f32 = 22.0;

/// The Arabic names of the surahs, drawn once into one texture.
struct Names {
    texture: TextureHandle,
    sprites: HashMap<u64, Sprite>,
    pixels_per_point: f32,
}

type NamesJob = (f32, ColorImage, HashMap<u64, Sprite>);

#[derive(Default)]
pub struct Lists {
    filter: String,
    names: Option<Names>,
    names_job: Option<Receiver<NamesJob>>,
    names_failed: bool,
    starts: JuzStarts,
}

/// The content column, scrolling inside `ui`, as a child to lay widgets out in.
fn column(ui: &mut Ui, env: &Env<'_>, add: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        let width = (quran_core::settings::content_width_px(env.settings.content_width) as f32).min(ui.available_width());
        let side = ((ui.available_width() - width) / 2.0).max(0.0) + COLUMN_PAD;
        ui.horizontal_top(|ui| {
            ui.add_space(side);
            ui.vertical(|ui| {
                ui.set_width((width - 2.0 * COLUMN_PAD).max(120.0));
                ui.add_space(24.0);
                add(ui);
                ui.add_space(40.0);
            });
        });
    });
}

fn status(ui: &mut Ui, env: &Env<'_>, loading: bool, error: Option<&str>, what: &str) -> bool {
    let mut retry = false;
    if let Some(e) = error {
        kit::notice(ui, env.colors, kit::Notice::Error, |ui| ui.label(format!("Could not load the list of {what}: {e}")));
        ui.vertical_centered(|ui| retry = kit::pill(ui, env.colors, "Try again", kit::Pill::Primary).clicked());
    } else if loading {
        ui.vertical_centered(|ui| {
            ui.add_space(32.0);
            ui.label(egui::RichText::new("Loading…").size(16.0).color(env.colors.muted));
        });
    }
    retry
}

/// Which card is in `row` of column `column` (0 at the right) when `count` cards fill `rows` rows down
/// each column in turn.
fn cell(count: usize, rows: usize, row: usize, column: usize) -> Option<usize> {
    Some(column * rows + row).filter(|&i| row < rows && i < count)
}

/// Cards in equal columns (at most `most`), counting down each column and the columns right to left as
/// the mushaf reads; `card` paints one into its rectangle and `height` says how tall each one is.
fn grid(ui: &mut Ui, count: usize, most: usize, height: impl Fn(usize) -> f32, mut card: impl FnMut(&mut Ui, usize, Rect)) {
    let width = ui.available_width();
    let columns = (((width + GAP) / (CARD_MIN + GAP)).floor() as usize).clamp(1, most.max(1));
    let card_width = (width - GAP * (columns - 1) as f32) / columns as f32;
    let rows = count.div_ceil(columns);
    for row in 0..rows {
        let items: Vec<(usize, usize)> = (0..columns).filter_map(|c| cell(count, rows, row, c).map(|i| (c, i))).collect();
        let tallest = items.iter().map(|&(_, i)| height(i)).fold(0.0, f32::max);
        let (rect, _) = ui.allocate_exact_size(vec2(width, tallest), Sense::hover());
        if ui.is_rect_visible(rect) {
            for (column, i) in items {
                let right = rect.right() - column as f32 * (card_width + GAP);
                card(ui, i, Rect::from_min_size(pos2(right - card_width, rect.top()), vec2(card_width, tallest)));
            }
        }
        ui.add_space(GAP);
    }
}

fn card_frame(ui: &Ui, env: &Env<'_>, rect: Rect, hot: bool) {
    let stroke = Stroke::new(1.0, if hot { env.colors.accent } else { env.colors.border });
    ui.painter().rect(rect, CornerRadius::same(10), env.colors.card, stroke, StrokeKind::Inside);
}

impl Lists {
    /// Free the textures, and the page fonts the juz tiles were being drawn with (the list is not on screen).
    pub fn release(&mut self, fonts: &mut crate::fonts::FontStore) {
        self.names = None;
        self.names_job = None;
        self.starts.release(fonts);
    }

    /// Draw the Arabic names once the text font and the chapter list are there.
    fn ensure_names(&mut self, ui: &Ui, env: &mut Env<'_>) {
        let ppp = ui.ctx().pixels_per_point();
        match self.names_job.as_ref().map(task::poll) {
            Some(Poll::Done((drawn_for, image, sprites))) => {
                self.names_job = None;
                let texture = ui.ctx().load_texture("surah-names", image, TextureOptions::LINEAR);
                self.names = Some(Names { texture, sprites, pixels_per_point: drawn_for });
            }
            Some(Poll::Lost) => {
                // The names could not be drawn: the list stays as it is, with the English names.
                self.names_job = None;
                self.names_failed = true;
            }
            Some(Poll::Pending) | None => {}
        }
        let current = self.names.as_ref().is_some_and(|n| n.pixels_per_point == ppp);
        if current || self.names_failed || self.names_job.is_some() || env.chapters.is_empty() {
            return;
        }
        let Some(fallback) = env.fonts.fallback() else { return };
        let requests = env
            .chapters
            .iter()
            .map(|c| Request { key: u64::from(c.id), glyph: None, text: Some(Text::plain(c.name_arabic.clone(), 1.0)) })
            .collect();
        self.names_job = Some(task::run(task::Pool::Draw, ui.ctx(), move || {
            let job = sheet::Job { requests, fonts: Vec::new(), fallback: Some(fallback), ornaments: None, px_per_em: NAME_SIZE * ppp, palette: Palette::Light };
            let sheet = sheet::build(job);
            (ppp, crate::sheet::image(sheet.width, sheet.height, sheet.rgba), sheet.sprites)
        }));
    }

    /// The surah list. Returns the view to open, if a card was clicked.
    pub fn surahs(&mut self, ui: &mut Ui, env: &mut Env<'_>, loading: bool, error: Option<&str>, retry: &mut bool) -> Option<Location> {
        self.ensure_names(ui, env);
        let mut open = None;
        column(ui, env, |ui| {
            ui.vertical_centered(|ui| {
                let hint = "Filter by number or name (e.g. 18, kahf, 2:255)";
                ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text(hint).desired_width(400.0f32.min(ui.available_width() - 20.0)).margin(egui::Margin::symmetric(12, 8)));
            });
            ui.add_space(12.0);
            // A typed reference like "2:255" offers a direct jump.
            if let Ok(reference) = parse::parse_chapter_segment(&self.filter)
                && let Some(span) = reference.span
                && let Ok(view) = (View::Surah { chapter: reference.chapter, span: Some(span) }).checked()
            {
                let label = format!("Go to verse {}:{} →", reference.chapter, span.segment());
                if kit::link(ui, env.colors, &label, 15.0).clicked() {
                    open = Some(view.at(None));
                }
                ui.add_space(12.0);
            }
            *retry |= status(ui, env, loading, error, "surahs");
            let shown: Vec<&Chapter> = env.chapters.iter().filter(|c| chapter_matches(c, &self.filter)).collect();
            if shown.is_empty() && !env.chapters.is_empty() {
                ui.vertical_centered(|ui| {
                    let text = format!("No surah matches “{}”.", self.filter.trim());
                    ui.label(egui::RichText::new(text).color(env.colors.muted));
                });
            }
            let names = self.names.as_ref();
            for (title, members) in surah_groups(env, &shown) {
                if let Some(title) = title {
                    heading(ui, env, &title);
                }
                grid(ui, members.len(), 3, |_| 62.0, |ui, i, rect| {
                    let chapter = members[i];
                    let response = ui.interact(rect, ui.scope_id().with(("surah", chapter.id)), Sense::click());
                    surah_card(ui, env, rect, chapter, names, response.hovered());
                    if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        open = Some(View::surah(chapter.id).at(None));
                    }
                });
            }
        });
        open
    }
}

/// A group's title, small and capitalised like the search results' groups, at the right like the cards' first column.
fn heading(ui: &mut Ui, env: &Env<'_>, title: &str) {
    ui.add_space(6.0);
    // Painted into a row of its own height: a right-to-left layout here would take all the height left.
    let text = ui.painter().layout_no_wrap(title.to_uppercase(), FontId::proportional(12.0), env.colors.muted);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), text.size().y), Sense::hover());
    ui.painter().galley(pos2(row.right() - text.size().x, row.top()), text, env.colors.muted);
    ui.add_space(8.0);
}

/// "Juz 1–10" for the ajzāʾ `from..=to`.
fn juz_run(from: u8, to: u8) -> String {
    format!("Juz {from}–{to}")
}

/// The surahs in the runs of ajzāʾ they start in; one untitled group while the ajzāʾ are not known.
fn surah_groups<'a>(env: &Env<'_>, shown: &[&'a Chapter]) -> Vec<(Option<String>, Vec<&'a Chapter>)> {
    if env.juzs.is_empty() {
        return vec![(None, shown.to_vec())];
    }
    let mut first = 1;
    SURAH_GROUPS
        .iter()
        .map(|&last| {
            let members = shown.iter().copied().filter(|c| (first..=last).contains(&juz_of(env.juzs, c.id, 1).unwrap_or(1))).collect();
            let title = juz_run(first, last);
            first = last + 1;
            (Some(title), members)
        })
        .filter(|(_, members): &(_, Vec<_>)| !members.is_empty())
        .collect()
}

/// A tile's number in its badge, at the top right (the lists read right to left); returns the badge.
fn number_badge(ui: &Ui, env: &Env<'_>, rect: Rect, number: u16) -> Rect {
    let badge = Rect::from_min_size(pos2(rect.right() - 16.0 - 38.0, rect.top() + 12.0), vec2(38.0, 38.0));
    ui.painter().rect_filled(badge, CornerRadius::same(8), env.colors.accent_tint());
    kit::centered_text(ui, badge.center(), &number.to_string(), 14.4, env.colors.accent);
    badge
}

/// Arabic name ... name | number, right to left, with the translated name and verse count under the name.
fn surah_card(ui: &Ui, env: &Env<'_>, rect: Rect, chapter: &Chapter, names: Option<&Names>, hot: bool) {
    let colors = env.colors;
    card_frame(ui, env, rect, hot);
    let badge = number_badge(ui, env, rect, chapter.id);
    let mut left = rect.left() + 16.0;
    if let Some(names) = names
        && let Some(sprite) = names.sprites.get(&u64::from(chapter.id))
    {
        let mut mesh = Mesh::with_texture(names.texture.id());
        let baseline = rect.center().y + NAME_SIZE * 0.3;
        let mut pen = left + sprite.advance * NAME_SIZE;
        for part in &sprite.parts {
            pen -= part.advance * NAME_SIZE;
            let min = pos2(pen + part.left * NAME_SIZE, baseline - part.top * NAME_SIZE);
            let image = Rect::from_min_size(min, vec2(part.size[0], part.size[1]) * NAME_SIZE);
            mesh.add_rect_with_uv(image, Rect::from_min_max(pos2(part.uv[0], part.uv[1]), pos2(part.uv[2], part.uv[3])), colors.fg);
        }
        ui.painter().add(Shape::mesh(mesh));
        left += sprite.advance * NAME_SIZE + 10.0;
    }
    let right = badge.left() - 12.8;
    let room = (right - left).max(40.0);
    let name = ui.painter().layout(chapter.name_simple.clone(), FontId::proportional(15.5), colors.fg, room);
    let meta = format!("{} · {} verses", chapter.translated_name.name, chapter.verses_count);
    let meta = ui.painter().layout(meta, FontId::proportional(12.8), colors.muted, room);
    let top = rect.center().y - (name.size().y + meta.size().y + 2.0) / 2.0;
    let meta_top = top + name.size().y + 2.0;
    ui.painter().galley(pos2(right - name.size().x, top), name, colors.fg);
    ui.painter().galley(pos2(right - meta.size().x, meta_top), meta, colors.muted);
}

/// Height of a juz tile's title row: its number badge (as on the surah tiles) and a little room below.
const JUZ_TITLE: f32 = 56.0;
const JUZ_ROW: f32 = 26.0;
/// Height of the first verse's line, in verse-text sizes: a mushaf line's glyphs (their ink reaches about 1.25 em
/// above the baseline and 0.5 below) with a little room.
const JUZ_VERSE_LINE: f32 = 2.0;
const JUZ_GROUPS: [(u8, u8); 3] = [(1, 10), (11, 20), (21, 30)];

impl Lists {
    /// The juz list: each juz with its first verse and the surah and ayah it starts at.
    pub fn juzs(&mut self, ui: &mut Ui, env: &mut Env<'_>, loading: bool, error: Option<&str>, retry: &mut bool) -> Option<Location> {
        self.starts.ensure(ui, env);
        let starts = &self.starts;
        let size = crate::juz_start::size(env.settings.arabic_font_scale);
        let height = JUZ_TITLE + size * JUZ_VERSE_LINE + JUZ_ROW + 10.0;
        let mut open = None;
        column(ui, env, |ui| {
            *retry |= status(ui, env, loading, error, "juz");
            for (from, to) in JUZ_GROUPS {
                let members: Vec<usize> = (0..env.juzs.len()).filter(|&i| (from..=to).contains(&env.juzs[i].juz_number)).collect();
                if members.is_empty() {
                    continue;
                }
                heading(ui, env, &juz_run(from, to));
                // Two columns at most: a wide tile shows more of the verse.
                grid(ui, members.len(), 2, |_| height, |ui, k, rect| {
                    if let Some(go) = juz_card(ui, env, starts, rect, &env.juzs[members[k]], size) {
                        open = Some(go);
                    }
                });
            }
        });
        open
    }
}

/// A juz tile, right to left: its number in a badge and "Juz N", its first verse at `size` points, and the surah
/// and ayah it starts at. The whole tile opens the juz.
fn juz_card(ui: &mut Ui, env: &Env<'_>, starts: &JuzStarts, rect: Rect, juz: &Juz, size: f32) -> Option<Location> {
    let colors = env.colors;
    let response = ui.interact(rect, ui.scope_id().with(("juz", juz.juz_number)), Sense::click());
    card_frame(ui, env, rect, response.hovered());
    let ink = if response.hovered() { colors.accent } else { colors.fg };
    let inner = rect.shrink2(vec2(16.0, 0.0));
    let title = Rect::from_min_size(inner.left_top(), vec2(inner.width(), JUZ_TITLE));
    let badge = number_badge(ui, env, rect, u16::from(juz.juz_number));
    let text = ui.painter().layout_no_wrap(format!("Juz {}", juz.juz_number), FontId::proportional(17.0), ink);
    ui.painter().galley(pos2(badge.left() - 12.8 - text.size().x, badge.center().y - text.size().y / 2.0), text, ink);
    let verse = Rect::from_min_size(pos2(inner.left(), title.bottom()), vec2(inner.width(), size * JUZ_VERSE_LINE - 4.0));
    starts.paint(ui, juz.juz_number, verse, size, colors.fg);
    if let Some((chapter, ayah)) = quran_core::lists::juz_start(juz) {
        let row = Rect::from_min_size(pos2(inner.left(), title.bottom() + size * JUZ_VERSE_LINE), vec2(inner.width(), JUZ_ROW));
        let name = find_chapter(env.chapters, chapter).map_or(format!("Surah {chapter}"), |c| c.name_simple.clone());
        let name = ui.painter().layout_no_wrap(format!("{chapter}. {name}"), FontId::proportional(15.0), Color32::PLACEHOLDER);
        let ayah = ui.painter().layout_no_wrap(format!("Ayah {ayah}"), FontId::proportional(13.6), Color32::PLACEHOLDER);
        ui.painter().galley(pos2(row.right() - name.size().x, row.center().y - name.size().y / 2.0), name, colors.fg);
        ui.painter().galley(pos2(row.left(), row.center().y - ayah.size().y / 2.0), ayah, colors.muted);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked().then(|| View::Juz(juz.juz_number).at(None))
}

#[cfg(test)]
mod tests {
    use super::cell;

    /// Each column, right to left, in rows.
    fn columns(count: usize, columns: usize) -> Vec<Vec<usize>> {
        let rows = count.div_ceil(columns);
        (0..columns).map(|c| (0..rows).filter_map(|r| cell(count, rows, r, c)).collect()).collect()
    }

    #[test]
    fn cards_count_down_each_column_then_the_next_to_the_left() {
        // Juz 1–10 in two columns: 1–5 at the right, 6–10 beside them.
        assert_eq!(columns(10, 2), [vec![0, 1, 2, 3, 4], vec![5, 6, 7, 8, 9]]);
        // An uneven count: the last column is the short one.
        assert_eq!(columns(7, 3), [vec![0, 1, 2], vec![3, 4, 5], vec![6]]);
        // One column: just down.
        assert_eq!(columns(3, 1), [vec![0, 1, 2]]);
        assert_eq!(cell(4, 2, 2, 0), None, "no row past the last");
    }
}
