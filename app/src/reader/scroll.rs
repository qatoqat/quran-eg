//! Scrolling a reader view: only the pages near the viewport are laid out and
//! hold a sprite sheet, and the line at the top of the viewport stays where it
//! is while the pages around it are measured, rescaled or redrawn.

use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use egui::{Key, Rect, Ui};
use quran_core::fonts::FontSet;
use quran_core::mushaf_layout::{Item, WordCell};
use quran_core::view::{Position, WordRef};

use super::blocks::{self, Block, JobInput, Spec};
use super::place::{self, Metrics};
use super::{Env, FONT_WAIT, MAX_PX_PER_EM, RESIZE_SETTLE, Reader};
use crate::glyphs::Palette;
use crate::task;

/// Pages fly past when one goes by in less than this (seconds): their sheets are not drawn then.
const FLYING: f32 = 0.175;
/// Once the view no longer flies, sheets wait this long more (seconds) before they are drawn.
const SETTLE: f64 = 0.12;
/// Pages are drawn ahead in the direction of the scroll by this long's travel (seconds; at most half a view), and
/// as much fewer behind.
const LEAD: f32 = 0.3;
/// How soon (seconds) the smoothed speed follows the scroll.
const SMOOTH: f32 = 0.1;
/// The speed is measured over at least this long (seconds).
const WINDOW: f32 = 0.05;

/// How fast the reader scrolls the view: pages flying past are not drawn, and pages are drawn ahead the way it goes.
#[derive(Default)]
pub(super) struct Pace {
    /// How far the reader had moved the view (`Reader::travel`), and when.
    last: Option<(f64, f32)>,
    /// The speed, smoothed: points a second, down positive.
    velocity: f32,
    /// Until when sheets wait.
    hold: f64,
}

impl Pace {
    /// Take in how far the reader has moved the view by `now`. Whether pages may be drawn: not while it moves faster
    /// than `limit` points a second (a jump counts), nor for [`SETTLE`] after.
    pub fn update(&mut self, now: f64, travel: f32, limit: f32) -> bool {
        let Some((then, was)) = self.last else {
            self.last = Some((now, travel));
            return now >= self.hold;
        };
        let (dt, moved) = ((now - then) as f32, travel - was);
        if moved.abs() > limit * FLYING {
            // A page or more at once: a jump.
            self.hold = now + SETTLE;
            self.last = Some((now, travel));
        } else if dt >= WINDOW {
            // (Measured over a few frames: one frame's time is too uneven to divide by.)
            let speed = moved / dt;
            if speed.abs() > limit {
                self.hold = now + SETTLE;
            }
            // At rest it is at rest: no frame may come to let a smoothed speed die down.
            self.velocity = if speed == 0.0 { 0.0 } else { self.velocity + (speed - self.velocity) * (1.0 - (-dt / SMOOTH).exp()) };
            self.last = Some((now, travel));
        }
        now >= self.hold
    }

    /// How long until pages may be drawn, if they may not now.
    pub fn wait(&self, now: f64) -> Option<f64> {
        (self.hold > now).then_some(self.hold - now)
    }

    /// How far the view goes in `secs` seconds at its speed, down (0 going up).
    pub fn ahead(&self, secs: f32) -> f32 {
        self.velocity.max(0.0) * secs
    }

    /// How far (points) the pages drawn are shifted the way the view goes: down positive.
    pub fn lead(&self, view: f32) -> f32 {
        (self.velocity * LEAD).clamp(-0.5 * view, 0.5 * view)
    }
}

/// The span (from the top of the pages) whose pages are laid out and drawn, for a view `view` high whose top is
/// at `view_top`: a view above it and two below, shifted by `lead` the way it goes.
pub(super) fn near(view_top: f32, view: f32, lead: f32) -> (f32, f32) {
    (view_top - view + lead, view_top + 2.0 * view + lead)
}

/// The order pages near the view are drawn in: those in it first, then by how far they are, those the way it goes
/// before the others. `gap`: how far the page is from the view (0 in it, negative above).
pub(super) fn draw_order(gap: f32, lead: f32) -> f32 {
    let ahead = if lead < 0.0 { gap <= 0.0 } else { gap >= 0.0 };
    gap.abs() * if ahead { 1.0 } else { 2.0 }
}

/// Where the top of the viewport is inside a page.
enum Anchor {
    /// This far (0..=1) down a row.
    Row { row: usize, part: f32 },
    /// This far (0..=1) down the page, when it has not been laid out.
    Page(f32),
}

fn anchor_in(block: &Block, offset: f32) -> Anchor {
    let row = block.placed.as_ref().and_then(|p| {
        let (i, row) = p.rows.iter().enumerate().rev().find(|(_, r)| r.y <= offset)?;
        (offset < row.y + row.height).then(|| Anchor::Row { row: i, part: (offset - row.y) / row.height.max(1.0) })
    });
    row.unwrap_or(Anchor::Page(offset / block.height.max(1.0)))
}

fn resolve(block: &Block, anchor: &Anchor) -> f32 {
    match anchor {
        Anchor::Row { row, part } => match block.placed.as_ref().and_then(|p| p.rows.get(*row)) {
            Some(r) => r.y + part * r.height,
            None => 0.0,
        },
        Anchor::Page(part) => part * block.height,
    }
}

/// Is the page's font settled: loaded into the sheet, or failed for good?
fn settled(block: &Block, env: &Env<'_>, set: FontSet) -> bool {
    match block.page.page {
        Some(page) => block.sheet.as_ref().is_some_and(|s| s.spec.fonts[0]) || env.fonts.page_failed(set, page),
        None => block.sheet.is_some(),
    }
}

/// Whether a sheet should wait for a font still loading (`pending`), and if so for how much longer: from the first
/// time it waited (`since`, kept between frames) up to [`FONT_WAIT`]. Nothing pending, the wait starts over.
pub(super) fn font_wait(pending: bool, since: &mut Option<f64>, now: f64) -> Option<f64> {
    if !pending {
        *since = None;
        return None;
    }
    let left = *since.get_or_insert(now) + FONT_WAIT - now;
    (left > 0.0).then_some(left)
}

/// The widest line (at scale 1) a page on screen is laid out for: the one it was shown with (`kept`), while the
/// widest line known (`widest`) only grows (the scale only shrinks); else that. `None` in `kept`: not on screen.
pub(super) fn held(kept: Option<Option<f32>>, widest: Option<f32>) -> Option<Option<f32>> {
    Some(kept.filter(|w| *w <= widest).unwrap_or(widest))
}

/// A guess at the height of the translations under a page that hasn't drawn them yet.
pub(super) fn below_estimate(block: &Block, env: &Env<'_>) -> f32 {
    let per_verse = 60.0 + 80.0 * env.settings.translations.len().max(1) as f32;
    block.page.verse_keys.len() as f32 * per_verse
}

/// Lay `block` out if what its geometry depends on has changed.
fn place_block(block: &mut Block, ctx: &egui::Context, env: &Env<'_>, m: &Metrics, set: FontSet) {
    let settled = settled(block, env, set);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    m.hash(&mut hasher);
    (block.sheet.as_ref().map(|s| s.version), block.cells, settled, env.bismillah.is_some()).hash(&mut hasher);
    let stamp = hasher.finish();
    // Verse translations under the page: as measured when drawn, or a guess until then.
    block.below = match (env.settings.page_translations(), block.below > 0.0) {
        (false, _) => 0.0,
        (true, true) => block.below,
        (true, false) => below_estimate(block, env),
    };
    if let Some(placed) = block.placed.as_ref().filter(|p| p.stamp == stamp) {
        block.height = placed.height + block.below;
        return;
    }
    let placed = ctx.fonts_mut(|fonts| {
        let input = place::Input {
            block: &block.page,
            metrics: m,
            sprites: block.sheet.as_ref().map(|s| &s.sprites),
            settled,
            bismillah: env.bismillah,
            layout: &mut |job| fonts.layout_job(job),
        };
        place::place(input, stamp)
    });
    if placed.word_count != block.cells {
        // Cannot happen (every cell of every line is placed), so say so if it does.
        eprintln!("quran-eg: page {:?}: {} of {} words were placed", block.key.0, placed.word_count, block.cells);
    }
    block.height = placed.height + block.below;
    if let Some(natural) = placed.natural {
        // Never narrower than measured before: the shared scale only settles downwards.
        let natural = natural / m.fit;
        block.natural = Some(block.natural.map_or(natural, |old| old.max(natural)));
    }
    block.placed = Some(placed);
}

impl Reader {
    /// Wheel and keys.
    pub(super) fn scroll_input(&mut self, ui: &Ui, area: Rect) {
        let (view, before) = (area.height(), self.scroll);
        if ui.rect_contains_pointer(area) {
            self.scroll -= ui.input(|i| i.smooth_scroll_delta.y);
        }
        self.touched = self.scroll != before;
        if ui.ctx().egui_wants_keyboard_input() {
            return;
        }
        let step = ui.input(|i| {
            let page = view * 0.9;
            let mut step = 0.0;
            for (key, amount) in [
                (Key::ArrowDown, 60.0),
                (Key::ArrowUp, -60.0),
                (Key::PageDown, page),
                (Key::PageUp, -page),
                (Key::Space, if i.modifiers.shift { -page } else { page }),
                (Key::Home, f32::NEG_INFINITY),
                (Key::End, f32::INFINITY),
            ] {
                if i.key_pressed(key) {
                    step += amount;
                }
            }
            step
        });
        self.scroll = (self.scroll + step).max(0.0);
        self.touched = self.scroll != before;
        // (`End` is brought back to the last page by the clamp that follows placement.)
        if self.scroll.is_infinite() {
            self.scroll = self.top_height + self.blocks.iter().map(|b| b.height).sum::<f32>() + self.bottom_height;
        }
    }

    /// Scroll to the position the view was opened at once its verse is there,
    /// loading more verses until it is.
    pub(super) fn open_pending(&mut self, ctx: &egui::Context, env: &Env<'_>, m: &Metrics) {
        let Some(target) = self.pending else { return };
        if !self.feed.has_verse(&target.verse_key()) {
            if self.feed.complete() || self.error.is_some() {
                self.pending = None; // not in this view (or not reachable now): stay at the top
            } else {
                self.load_more(ctx, env.client);
            }
            return;
        }
        self.pending = None;
        // The word itself, else the first word of its verse.
        let find = |matches: &dyn Fn(&WordCell) -> bool| {
            self.blocks.iter().enumerate().find_map(|(b, block)| {
                let holds = |item: &Item| match item {
                    Item::Line { cells, .. } | Item::Flow { cells, .. } => cells.iter().any(matches),
                    _ => false,
                };
                Some((b, block.page.items.iter().position(holds)?))
            })
        };
        let verse = (target.chapter, target.verse);
        let Some((index, mut item)) = find(&|c| c.at() == target).or_else(|| find(&|c| (c.chapter, c.verse_number) == verse)) else {
            return;
        };
        if std::mem::take(&mut self.head) {
            let head = |i: &Item| matches!(i, Item::SurahHeader { chapter } | Item::Bismillah { chapter } if *chapter == target.chapter);
            item = self.blocks[index].page.items[..item].iter().position(head).unwrap_or(item);
        }
        let set = FontSet::of(env.settings.mushaf_font);
        place_block(&mut self.blocks[index], ctx, env, m, set);
        let above: f32 = self.blocks[..index].iter().map(|b| b.height).sum();
        let row = self.blocks[index].placed.as_ref().and_then(|p| p.rows.iter().find(|r| r.item == item)).map_or(0.0, |r| r.y);
        // A little above the line: marks on tall letters rise above its box.
        self.scroll = (self.top_height + above + row - m.em * 0.3).max(0.0);
    }

    /// Lay out the pages near the viewport and see to their sheets, keeping the
    /// line at the top of the viewport where it is.
    pub(super) fn place_near(&mut self, ctx: &egui::Context, env: &mut Env<'_>, m: &Metrics, view: f32) {
        let view_top = self.scroll - self.top_height;
        let mut anchor = None;
        let mut top = 0.0;
        for (i, block) in self.blocks.iter().enumerate() {
            if view_top >= top && view_top < top + block.height {
                anchor = Some((i, anchor_in(block, view_top - top)));
                break;
            }
            top += block.height;
        }

        let set = FontSet::of(env.settings.mushaf_font);
        let now = ctx.input(|i| i.time);
        // Flying past pages faster than one in FLYING: none is drawn until the view slows down. (A page: the tallest
        // laid out, those near the view; a short one, a surah's end, would make reading speed look like flying.)
        let page = self.blocks.iter().filter_map(|b| b.placed.as_ref()).map(|p| p.height).fold(view * 0.5, f32::max);
        let may_draw = self.pace.update(now, self.travel, page / FLYING);
        if let Some(wait) = self.pace.wait(now) {
            ctx.request_repaint_after_secs(wait as f32);
        }
        let lead = self.pace.lead(view);
        let (from, to) = near(view_top, view, lead);
        let rest = near(view_top, view, 0.0);
        let mut wanted = Vec::new();
        let px = |m: &Metrics| ((m.em * ctx.pixels_per_point()).min(MAX_PX_PER_EM) * 4.0).round() / 4.0;
        let px_per_em = px(m);
        if px_per_em != self.px_per_em {
            self.px_per_em = px_per_em;
            self.px_changed = now;
        }
        let widest = self.widest();
        let mut top = 0.0;
        for i in 0..self.blocks.len() {
            let height = self.blocks[i].height;
            let near = top + height >= from && top <= to;
            let kept = top + height >= from.min(rest.0) && top <= to.max(rest.1);
            let in_view = top + height > view_top && top < view_top + view;
            let gap = if in_view { 0.0 } else if top >= view_top { top - view_top - view } else { top + height - view_top };
            top += height;
            let block = &mut self.blocks[i];
            // A page on screen keeps the scale it was shown at while a wider line found on another page shrinks the
            // rest: its words do not move under the reader. Out of view it takes the new one.
            block.held = held(block.held.filter(|_| in_view && block.shown.is_some()), widest);
            if near {
                let held = block.held.filter(|w| *w != widest);
                let m = held.map_or(*m, |w| super::metrics_for(env.settings, env.colors.muted, self.column, w));
                self.blocks[i].px_per_em = px(&m);
                wanted.push((draw_order(gap, lead), i, px(&m)));
                place_block(&mut self.blocks[i], ctx, env, &m, set);
            } else if !kept {
                // Gone from near the view (with the lead or without) before its sheet was drawn: not drawn after all.
                block.cancel_job();
            }
        }
        if may_draw {
            wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, i, px) in wanted {
                self.request_sheet(i, ctx, env, set, now, px);
            }
        }

        if let Some((i, anchor)) = anchor {
            let new_top: f32 = self.blocks[..i].iter().map(|b| b.height).sum();
            self.scroll += new_top + resolve(&self.blocks[i], &anchor) - view_top;
        }
    }

    /// Show the pages that are ready to be shown: laid out, with their sheet (or none to come). Those in view
    /// appear together, once the scale they share has settled (`stable`), so none is shown at a size about to
    /// change; when none is in view yet (the view opened, or a jump), also once the pages near it being drawn are,
    /// as they may change the scale too. Each fades in from when it is shown (see `fade_in`). The last page, while
    /// more verses are coming (`growing`), is not shown: its next words would change its last lines.
    pub(super) fn reveal(&mut self, now: f64, view: f32, stable: bool, growing: bool) {
        if !stable {
            return;
        }
        let view_top = self.scroll - self.top_height;
        let (from, to) = near(view_top, view, self.pace.lead(view));
        let (mut top, mut in_view, mut waiting, mut seen, mut drawing) = (0.0, Vec::new(), false, false, false);
        let last = self.blocks.len().saturating_sub(1);
        for (i, block) in self.blocks.iter_mut().enumerate() {
            let (block_top, bottom) = (top, top + block.height);
            top = bottom;
            let visible = bottom > view_top && block_top < view_top + view;
            if block.shown.is_some() {
                seen |= visible;
                continue;
            }
            if growing && i == last {
                continue;
            }
            // (Its sheet of the size wanted: one of another size, the scale having changed, is about to be drawn
            // again, its words a hair off from where they will be.)
            let drawn = block.sheet.as_ref().is_some_and(|s| s.spec.px_per_em == block.px_per_em);
            let ready = block.placed.is_some() && (drawn || block.bare);
            if visible {
                in_view.push(i);
                waiting |= !ready;
            } else if ready {
                block.shown = Some(now);
            } else {
                drawing |= block.job.is_some() && bottom >= from && block_top <= to;
            }
        }
        if !waiting && (seen || !drawing) && !in_view.is_empty() {
            for i in in_view {
                self.blocks[i].shown = Some(now);
            }
            // The first the view shows: they fade in slower (see `fade_in`).
            self.opened_at.get_or_insert(now);
        }
    }

    /// Start drawing block `i`'s sheet if the one it has isn't what is wanted now.
    fn request_sheet(&mut self, i: usize, ctx: &egui::Context, env: &mut Env<'_>, set: FontSet, now: f64, px_per_em: f32) {
        let block = &mut self.blocks[i];
        // A page font is let go once its page's sheet is drawn with it (see `release_far`), and had
        // again only to draw that sheet anew: until then the sheet counts it as there.
        let had = block.sheet.as_ref().filter(|s| s.spec.set == set).map_or([false; 2], |s| [s.spec.fonts[0], s.spec.fonts[1]]);
        let wanted = [block.page.page, block.has_bismillah().then_some(1)];
        let mut fonts = [None, None];
        let mut there = [false; 2];
        let mut pending = false;
        for k in 0..2 {
            let Some(page) = wanted[k] else { continue };
            let kept = had[k] && !env.fonts.page_failed(set, page);
            fonts[k] = if kept { env.fonts.loaded_page(set, page) } else { env.fonts.page(set, page) };
            there[k] = fonts[k].is_some() || kept;
            pending |= !there[k] && env.fonts.page_loading(set, page);
        }
        let fallback = env.fonts.fallback();
        let has_banner = block.page.items.iter().any(|i| matches!(i, Item::SurahHeader { .. }));
        let ornaments = if has_banner { env.fonts.ornaments() } else { None };
        pending |= env.fonts.loading(fallback.is_none(), has_banner && ornaments.is_none());
        let spec = Spec {
            px_per_em,
            // A single-colour font has no palettes: the theme tints it when drawn.
            palette: if set.coloured() { env.colors.glyphs } else { Palette::Light },
            set,
            fonts: [there[0], there[1], fallback.is_some(), ornaments.is_some()],
            content: blocks::content_stamp(block, env.chapters, env.bismillah),
            // (A single-colour font has nothing to make more vivid.)
            glow: if set.coloured() && env.settings.pointer.enabled { env.settings.pointer.glow.min(10) } else { 0 },
        };
        // No font at all, and none on its way: the page is shown without a sheet, its words as marked boxes.
        block.bare = !spec.fonts.contains(&true) && !pending;
        if !spec.fonts.contains(&true) || spec.px_per_em <= 0.0 {
            return; // nothing to draw with (yet)
        }
        if block.sheet.as_ref().is_some_and(|s| s.spec == spec) || block.drawing(&spec) {
            return;
        }
        // A font on its way (2-3 ms from the disk cache, longer from the network) is waited for, the page left as it
        // is meanwhile: drawn without it, its words would change shape and place when it came.
        if let Some(left) = font_wait(pending, &mut block.font_wait, now) {
            ctx.request_repaint_after_secs(left as f32);
            return;
        }
        // While the size keeps changing (a window being resized), the sheet a page shown has is scaled.
        if block.shown.is_some() && block.sheet.as_ref().is_some_and(|s| s.spec.same_but_size(&spec)) && now - self.px_changed < RESIZE_SETTLE {
            ctx.request_repaint_after_secs(RESIZE_SETTLE as f32);
            return;
        }
        // A font let go is loaded again first (from the disk cache: a few ms), the old sheet shown meanwhile.
        for k in 0..2 {
            if there[k] && fonts[k].is_none() {
                fonts[k] = wanted[k].and_then(|page| env.fonts.page(set, page));
                if fonts[k].is_none() {
                    return;
                }
            }
        }
        let [page_font, first_font] = fonts;
        // What was being drawn for it is out of date.
        block.cancel_job();
        let cancelled = Arc::new(AtomicBool::new(false));
        block.job = Some((spec.clone(), cancelled.clone()));
        block.asked = web_time::Instant::now();
        let input = JobInput {
            cancelled,
            key: block.key,
            spec,
            requests: blocks::requests(&block.page, env.chapters, env.bismillah),
            fonts: vec![page_font, first_font],
            fallback,
            ornaments,
        };
        let mut drawing = blocks::Drawing::new(input);
        task::spawn_steps(task::Pool::Draw, ctx, &self.sheets.0, move |deadline| drawing.step(deadline));
    }

    /// The reading position: the first word of the first line whose middle is
    /// below the top of the viewport.
    pub(super) fn track_position(&mut self, m: &Metrics) {
        let view_top = self.scroll - self.top_height;
        let mut top = 0.0;
        for block in &self.blocks {
            let block_top = top;
            top += block.height;
            if top <= view_top {
                continue;
            }
            let Some(placed) = &block.placed else { return };
            let line = placed.rows.iter().filter(|r| r.is_text()).find_map(|row| {
                let word = row.words().first()?;
                (block_top + row.y + word.y + m.line_height() / 2.0 > view_top + 4.0).then_some((row.item, word.cell?.1))
            });
            let Some((item, index)) = line else { continue };
            let cell = match &block.page.items[item] {
                Item::Line { cells, .. } | Item::Flow { cells, .. } => cells.get(index),
                _ => None,
            };
            if let Some(cell) = cell
                && let Some(at) = WordRef::parse(&cell.location())
            {
                let page = cell.page.or(block.page.page).unwrap_or(0);
                self.position = Some(Position { at, page, top: self.scroll < 8.0 });
            }
            return;
        }
    }

    /// Free the sheets, placements and fonts of pages far from the viewport: a
    /// quarter of a view outside what `place_near` keeps drawn (see `near`), so a page
    /// scrolled back to is drawn again (a few ms on a worker) rather than kept.
    /// A page font goes as soon as its sheet is drawn with it.
    pub(super) fn release_far(&mut self, env: &mut Env<'_>, view: f32) {
        let view_top = self.scroll - self.top_height;
        // (Both with the lead and without, so a page is not let go and drawn again as the speed changes.)
        let (lead, rest) = (near(view_top, view, self.pace.lead(view)), near(view_top, view, 0.0));
        let (from, to) = (lead.0.min(rest.0), lead.1.max(rest.1));
        let set = FontSet::of(env.settings.mushaf_font);
        // Page 1's font (a few dozen kB) draws every Bismillah line and the voice pointer's preview: kept.
        let mut keep: Vec<u16> = vec![1];
        let mut top = 0.0;
        for block in &mut self.blocks {
            let bottom = top + block.height;
            if bottom < from - 0.25 * view || top > to + 0.25 * view {
                block.release();
            } else if block.job.is_some() || !block.sheet.as_ref().is_some_and(|s| s.spec.set == set && s.spec.fonts[0]) {
                // Its font is still to be drawn with; once in the sheet it is let go.
                keep.extend(block.page.page);
            }
            top = bottom;
        }
        env.fonts.retain_pages(|s, page| s == set && keep.contains(&page));
    }

    /// With `QURAN_EG_STATS` set: once a second, what the view holds in memory.
    pub(super) fn report(&mut self, ctx: &egui::Context, env: &Env<'_>) {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let now = ctx.input(|i| i.time);
        if !*ON.get_or_init(|| std::env::var_os("QURAN_EG_STATS").is_some()) || now - self.reported < 1.0 {
            return;
        }
        self.reported = now;
        let sheets: Vec<[usize; 2]> = self.blocks.iter().filter_map(|b| b.sheet.as_ref()).map(|s| s.texture.size()).collect();
        let bytes: usize = sheets.iter().map(|s| s[0] * s[1] * 4).sum();
        eprintln!(
            "stats: {} verses, {} pages, {} placed, {} sheets ({:.1} MB), {} page fonts, scroll {:.0}",
            self.feed.verses.len(),
            self.blocks.len(),
            self.blocks.iter().filter(|b| b.placed.is_some()).count(),
            sheets.len(),
            bytes as f64 / 1_048_576.0,
            env.fonts.loaded_pages(),
            self.scroll,
        );
    }
}
