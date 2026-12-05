//! A page's sprite sheet: every word of a mushaf page (QCF glyphs, or shaped
//! fallback text) rasterised into one image, so a page is one texture and one
//! mesh. Built off the UI thread; the reader uploads it and frees it when the
//! page scrolls away.

use std::collections::HashMap;
use std::sync::Arc;

use crate::arabic::{ArabicFont, Ornaments, TextMask};
use crate::glyphs::{PageGlyphs, Palette};

/// Gap between sprites in the sheet, so linear filtering never bleeds a neighbour in.
const PAD: u32 = 2;
/// Sheets are packed in rows no wider than this.
const MAX_WIDTH: u32 = 2048;

/// What to draw for one word (or label): its glyph in one of the job's fonts,
/// else its text in the fallback font, else nothing (the reader then draws a placeholder).
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub key: u64,
    /// Index into [`Job::fonts`] and the glyph character(s).
    pub glyph: Option<(usize, String)>,
    pub text: Option<Text>,
}

/// Text drawn by shaping instead of from a page font.
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    pub text: String,
    /// Font size relative to the glyph em.
    pub em: f32,
    pub font: TextFont,
    /// A box (width, height in glyph em) the ink is drawn to fit, at whatever
    /// size that takes: so it is shown pixel for pixel, never scaled.
    pub fit: Option<[f32; 2]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextFont {
    /// The fallback text face.
    Fallback,
    /// The same face, as a plain number.
    Number,
    /// The same face, only the signs of a word's text (its rub el hizb, pause marks, sajdah sign), where they are
    /// when the whole word is drawn.
    Signs,
    /// The surah banner's frame and name ornaments (ligatures).
    Frame,
    Names,
}

impl Text {
    pub fn plain(text: impl Into<String>, em: f32) -> Self {
        Self { text: text.into(), em, font: TextFont::Fallback, fit: None }
    }
}

pub struct Job {
    pub requests: Vec<Request>,
    pub fonts: Vec<Option<Arc<dyn PageGlyphs>>>,
    pub fallback: Option<Arc<ArabicFont>>,
    pub ornaments: Option<Arc<Ornaments>>,
    /// Device pixels per glyph em.
    pub px_per_em: f32,
    pub palette: Palette,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A glyph in a single-colour font or shaped text: coverage, tinted when drawn.
    Mask,
    /// A glyph with its own colours.
    Color,
}

/// One image in the sheet. Lengths are in glyph em.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Part {
    /// `[x0, y0, x1, y1]` in the sheet, 0..1.
    pub uv: [f32; 4],
    pub size: [f32; 2],
    /// Left edge from the pen position.
    pub left: f32,
    /// Top edge above the baseline.
    pub top: f32,
    pub advance: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sprite {
    pub kind: Kind,
    /// Drawn as a QCF glyph (not fallback text).
    pub glyph: bool,
    /// In reading order: the first part is the rightmost.
    pub parts: Vec<Part>,
    /// Total advance in glyph em.
    pub advance: f32,
}

/// Premultiplied RGBA8 pixels, read as bytes, kept as `Color32` so that the
/// image is made without a copy (a sheet can be tens of MB).
pub struct Rgba(Vec<egui::Color32>);

impl std::ops::Deref for Rgba {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        bytemuck::cast_slice(&self.0)
    }
}

impl std::ops::DerefMut for Rgba {
    fn deref_mut(&mut self) -> &mut [u8] {
        bytemuck::cast_slice_mut(&mut self.0)
    }
}

pub fn image(width: usize, height: usize, rgba: Rgba) -> egui::ColorImage {
    egui::ColorImage::new([width, height], rgba.0)
}

pub struct Sheet {
    pub width: usize,
    pub height: usize,
    pub rgba: Rgba,
    pub sprites: HashMap<u64, Sprite>,
    /// Requests whose glyph the font should have drawn but could not: shown as
    /// text (or a placeholder) instead, and reported.
    pub failed_glyphs: Vec<u64>,
    /// `(ascent, descent)` of the first font in em, when it was there.
    pub metrics: Option<(f32, f32)>,
}

/// Bytes of drawn pixels a builder keeps from drawing to packing. Past them a
/// bitmap is drawn twice, once for its size and again into the sheet: a big
/// sheet (tens of MB) is then not also held as loose bitmaps meanwhile.
const KEPT_BYTES: usize = 2 << 20;

struct Bitmap {
    width: u32,
    height: u32,
    left: f32,
    top: f32,
    advance: f32,
    source: Source,
    /// Its pixels as `source` draws them, or empty to draw them again.
    pixels: Vec<u8>,
}

/// What a bitmap was drawn from, to draw it again.
#[derive(Clone, Copy)]
enum Source {
    /// A page font's glyph: premultiplied RGBA8.
    Glyph { font: usize, ch: char },
    /// A request's text at this size: coverage, one byte a pixel.
    Text { request: usize, px: f32 },
}

impl Bitmap {
    /// Drop the pixels unless the budget still has room for them.
    fn keep_within(mut self, budget: &mut usize) -> Self {
        match budget.checked_sub(self.pixels.len()) {
            Some(left) => *budget = left,
            None => self.pixels = Vec::new(),
        }
        self
    }
}

struct Pending {
    key: u64,
    kind: Kind,
    glyph: bool,
    bitmaps: Vec<Bitmap>,
}

fn render_text(job: &Job, text: &Text, px: f32) -> Option<TextMask> {
    match text.font {
        TextFont::Fallback => job.fallback.as_ref()?.render(&text.text, px),
        TextFont::Number => job.fallback.as_ref()?.render_number(&text.text, px),
        TextFont::Signs => job.fallback.as_ref()?.render_signs(&text.text, px),
        TextFont::Frame => job.ornaments.as_ref()?.frame.render_ligatures(&text.text, px),
        TextFont::Names => job.ornaments.as_ref()?.names.render_ligatures(&text.text, px),
    }
}

/// Draw one request: its sprite if anything could be drawn, and whether its
/// glyph failed. Pixels are kept while `budget` lasts.
fn draw(job: &Job, index: usize, budget: &mut usize) -> (Option<Pending>, bool) {
    let request = &job.requests[index];
    let mut failed = false;
    let glyph = request.glyph.as_ref().and_then(|(font_index, code)| {
        let font = job.fonts.get(*font_index)?.as_ref()?;
        let drawn = glyph_bitmaps(font.as_ref(), *font_index, code, job);
        failed = drawn.is_none();
        let kind = if font.is_color() { Kind::Color } else { Kind::Mask };
        let bitmaps = drawn?.into_iter().map(|b| b.keep_within(budget)).collect();
        Some(Pending { key: request.key, kind, glyph: true, bitmaps })
    });
    let text = || {
        let text = request.text.as_ref()?;
        let mut px = job.px_per_em * text.em;
        let mut mask = render_text(job, text, px)?;
        if let Some([w, h]) = text.fit.filter(|_| mask.width > 0 && mask.height > 0) {
            px *= (w * job.px_per_em / mask.width as f32).min(h * job.px_per_em / mask.height as f32);
            mask = render_text(job, text, px)?;
        }
        let bitmap = Bitmap {
            width: mask.width,
            height: mask.height,
            left: mask.left,
            top: mask.top,
            advance: mask.advance,
            source: Source::Text { request: index, px },
            pixels: mask.alpha,
        };
        Some(Pending { key: request.key, kind: Kind::Mask, glyph: false, bitmaps: vec![bitmap.keep_within(budget)] })
    };
    (glyph.or_else(text), failed)
}

/// A sheet being built, a few requests at a time: so that in a browser, where
/// this runs between frames, no frame waits for a whole page.
pub struct Builder {
    job: Job,
    next: usize,
    pending: Vec<Pending>,
    failed_glyphs: Vec<u64>,
    /// Room left for kept pixels.
    budget: usize,
    /// Once everything is drawn: the sheet, being filled in.
    packing: Option<Packing>,
}

impl Builder {
    pub fn new(job: Job) -> Self {
        let pending = Vec::with_capacity(job.requests.len());
        Self { job, next: 0, pending, failed_glyphs: Vec::new(), budget: KEPT_BYTES, packing: None }
    }

    /// Draw requests until the deadline; the sheet once all are drawn.
    pub fn step(&mut self, deadline: &crate::task::Deadline) -> Option<Sheet> {
        while self.packing.is_none() && self.next < self.job.requests.len() {
            let (sprite, failed) = draw(&self.job, self.next, &mut self.budget);
            self.pending.extend(sprite);
            if failed {
                self.failed_glyphs.push(self.job.requests[self.next].key);
            }
            self.next += 1;
            if deadline.expired() {
                return None;
            }
        }
        let packing = self.packing.get_or_insert_with(|| {
            let metrics = self.job.fonts.first().and_then(|f| f.as_ref()).map(|f| f.metrics_em());
            let (pending, failed) = (std::mem::take(&mut self.pending), std::mem::take(&mut self.failed_glyphs));
            pack(pending, self.job.px_per_em, failed, metrics)
        });
        packing.fill(&self.job, deadline).then(|| self.packing.take().map(|p| p.sheet)).flatten()
    }
}

impl Builder {
    /// Give the job back, without its page fonts (to draw it as text after all).
    pub fn into_plain_job(mut self) -> Job {
        self.job.fonts.clear();
        self.job
    }
}

/// Build a whole sheet in one go.
pub fn build(job: Job) -> Sheet {
    let mut builder = Builder::new(job);
    loop {
        if let Some(sheet) = builder.step(&crate::task::Deadline::none()) {
            return sheet;
        }
    }
}

/// Every character of `code` must draw: a word is never shown half.
///
/// A character may draw nothing if it also takes no room: in the tajweed fonts
/// some words have a second glyph that is blank and has no advance (10:1:1 is
/// U+FC41 U+FC42, and U+FC42 is such a glyph). The word as a whole must leave ink.
fn glyph_bitmaps(font: &dyn PageGlyphs, font_index: usize, code: &str, job: &Job) -> Option<Vec<Bitmap>> {
    let mut any_ink = false;
    let bitmaps: Option<Vec<Bitmap>> = code
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|ch| {
            // `None`: the font has no such character, or cannot draw it.
            let image = font.rasterize(ch, job.px_per_em, job.palette, [255; 4])?;
            let ink = image.rgba.as_chunks::<4>().0.iter().any(|px| px[3] != 0);
            if !ink && image.advance != 0.0 {
                return None; // room for a glyph, and nothing in it
            }
            any_ink |= ink;
            Some(Bitmap {
                width: image.width,
                height: image.height,
                left: image.left,
                top: image.top,
                advance: image.advance,
                source: Source::Glyph { font: font_index, ch },
                pixels: image.rgba,
            })
        })
        .collect();
    bitmaps.filter(|b| !b.is_empty() && any_ink)
}

/// A packed sheet with its bitmaps still to copy in.
struct Packing {
    sheet: Sheet,
    /// Each with its place in the sheet.
    left: Vec<(u32, u32, Bitmap)>,
}

impl Packing {
    /// Copy bitmaps in (drawing again those not kept) until the deadline; `true` once all are in.
    fn fill(&mut self, job: &Job, deadline: &crate::task::Deadline) -> bool {
        while let Some((x, y, b)) = self.left.pop() {
            let (w, h) = (b.width as usize, b.height as usize);
            let pixels = if b.pixels.is_empty() { redraw(job, b.source, w, h) } else { Some(b.pixels) };
            let stride = self.sheet.width;
            match (pixels, b.source) {
                (Some(rgba), Source::Glyph { .. }) => {
                    for (row, src) in rgba.chunks_exact(w * 4).enumerate() {
                        let dst = ((y as usize + row) * stride + x as usize) * 4;
                        self.sheet.rgba[dst..dst + w * 4].copy_from_slice(src);
                    }
                }
                (Some(alpha), Source::Text { .. }) => {
                    for (row, src) in alpha.chunks_exact(w).enumerate() {
                        let dst = ((y as usize + row) * stride + x as usize) * 4;
                        for (px, a) in self.sheet.rgba[dst..dst + w * 4].as_chunks_mut::<4>().0.iter_mut().zip(src) {
                            *px = [*a; 4];
                        }
                    }
                }
                // Drawn before, so not expected: the sprite is left blank.
                (None, _) => {}
            }
            if deadline.expired() {
                return self.left.is_empty();
            }
        }
        true
    }
}

/// A bitmap's pixels again, as `source` drew them the first time (`w`×`h`).
fn redraw(job: &Job, source: Source, w: usize, h: usize) -> Option<Vec<u8>> {
    let (pixels, size) = match source {
        Source::Glyph { font, ch } => {
            let image = job.fonts.get(font)?.as_ref()?.rasterize(ch, job.px_per_em, job.palette, [255; 4])?;
            (image.rgba, (image.width, image.height))
        }
        Source::Text { request, px } => {
            let mask = render_text(job, job.requests.get(request)?.text.as_ref()?, px)?;
            (mask.alpha, (mask.width, mask.height))
        }
    };
    (size == (w as u32, h as u32)).then_some(pixels)
}

/// Shelf packing: sprites in rows, tallest first.
fn pack(pending: Vec<Pending>, px_per_em: f32, failed_glyphs: Vec<u64>, metrics: Option<(f32, f32)>) -> Packing {
    let mut order: Vec<(usize, usize)> = pending
        .iter()
        .enumerate()
        .flat_map(|(i, p)| (0..p.bitmaps.len()).map(move |j| (i, j)))
        .filter(|&(i, j)| pending[i].bitmaps[j].width > 0 && pending[i].bitmaps[j].height > 0)
        .collect();
    order.sort_by_key(|&(i, j)| std::cmp::Reverse(pending[i].bitmaps[j].height));
    let area: u64 = order
        .iter()
        .map(|&(i, j)| u64::from(pending[i].bitmaps[j].width + PAD) * u64::from(pending[i].bitmaps[j].height + PAD))
        .sum();
    let widest = order.iter().map(|&(i, j)| pending[i].bitmaps[j].width).max().unwrap_or(0) + PAD;
    let width = (((area as f64).sqrt() * 1.2) as u32).clamp(64, MAX_WIDTH).max(widest);

    let mut places: HashMap<(usize, usize), (u32, u32)> = HashMap::with_capacity(order.len());
    let (mut x, mut y, mut row_height) = (PAD, PAD, 0u32);
    for &(i, j) in &order {
        let b = &pending[i].bitmaps[j];
        if x + b.width + PAD > width && x > PAD {
            x = PAD;
            y += row_height + PAD;
            row_height = 0;
        }
        places.insert((i, j), (x, y));
        x += b.width + PAD;
        row_height = row_height.max(b.height);
    }
    let height = y + row_height + PAD;

    let (w, h) = (width as usize, height as usize);
    let rgba = Rgba(bytemuck::allocation::zeroed_vec(w * h));
    let mut sprites = HashMap::with_capacity(pending.len());
    let mut left = Vec::with_capacity(order.len());
    for (i, p) in pending.into_iter().enumerate() {
        let mut parts = Vec::with_capacity(p.bitmaps.len());
        let mut advance = 0.0;
        for (j, b) in p.bitmaps.into_iter().enumerate() {
            let (px, py) = places.get(&(i, j)).copied().unwrap_or((0, 0));
            parts.push(Part {
                uv: [
                    px as f32 / width as f32,
                    py as f32 / height as f32,
                    (px + b.width) as f32 / width as f32,
                    (py + b.height) as f32 / height as f32,
                ],
                size: [b.width as f32 / px_per_em, b.height as f32 / px_per_em],
                left: b.left / px_per_em,
                top: b.top / px_per_em,
                advance: b.advance / px_per_em,
            });
            advance += b.advance / px_per_em;
            if places.contains_key(&(i, j)) {
                left.push((px, py, b));
            }
        }
        sprites.insert(p.key, Sprite { kind: p.kind, glyph: p.glyph, parts, advance });
    }
    Packing { sheet: Sheet { width: w, height: h, rgba, sprites, failed_glyphs, metrics }, left }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bitmap(width: u32, height: u32, value: u8) -> Bitmap {
        let pixels = vec![value; (width * height * 4) as usize];
        Bitmap { width, height, left: 1.0, top: 8.0, advance: 10.0, source: Source::Glyph { font: 0, ch: 'a' }, pixels }
    }

    /// Packed, with every bitmap copied in.
    fn pack(pending: Vec<Pending>, px_per_em: f32, failed_glyphs: Vec<u64>, metrics: Option<(f32, f32)>) -> Sheet {
        let mut packing = super::pack(pending, px_per_em, failed_glyphs, metrics);
        let job = Job { requests: vec![], fonts: vec![], fallback: None, ornaments: None, px_per_em, palette: Palette::Light };
        assert!(packing.fill(&job, &crate::task::Deadline::none()));
        packing.sheet
    }

    #[test]
    fn image_reuses_the_sheets_buffer() {
        let sheet = pack(vec![Pending { key: 1, kind: Kind::Mask, glyph: true, bitmaps: vec![bitmap(30, 20, 7)] }], 20.0, vec![], None);
        let ptr = sheet.rgba.as_ptr();
        let image = image(sheet.width, sheet.height, sheet.rgba);
        assert_eq!(image.pixels.as_ptr().cast::<u8>(), ptr);
    }

    #[test]
    fn packs_without_overlap_and_keeps_every_sprite() {
        let pending: Vec<Pending> = (0..40u64)
            .map(|key| Pending {
                key,
                kind: Kind::Mask,
                glyph: true,
                bitmaps: vec![bitmap(10 + (key as u32 % 7) * 9, 12 + (key as u32 % 5) * 6, key as u8 + 1)],
            })
            .collect();
        let sheet = pack(pending, 20.0, vec![], None);
        assert_eq!(sheet.sprites.len(), 40);
        assert_eq!(sheet.rgba.len(), sheet.width * sheet.height * 4);
        for (key, sprite) in &sheet.sprites {
            let part = sprite.parts[0];
            let (x0, y0) = ((part.uv[0] * sheet.width as f32).round() as usize, (part.uv[1] * sheet.height as f32).round() as usize);
            let (x1, y1) = ((part.uv[2] * sheet.width as f32).round() as usize, (part.uv[3] * sheet.height as f32).round() as usize);
            // Its own pixels are all there (so nothing else was written over them)...
            for y in y0..y1 {
                for x in x0..x1 {
                    assert_eq!(sheet.rgba[(y * sheet.width + x) * 4], *key as u8 + 1, "sprite {key} at {x},{y}");
                }
            }
            // ...with an empty border around them.
            assert_eq!(sheet.rgba[(y0 * sheet.width + x0 - 1) * 4], 0);
            assert_eq!(sheet.rgba[((y0 - 1) * sheet.width + x0) * 4], 0);
            assert!((part.size[0] - (x1 - x0) as f32 / 20.0).abs() < 1e-4);
            assert!((sprite.advance - 0.5).abs() < 1e-6 && (part.top - 0.4).abs() < 1e-6);
        }
    }

    #[test]
    fn blank_and_multi_part_sprites() {
        let pending = vec![Pending {
            key: 7,
            kind: Kind::Color,
            glyph: true,
            bitmaps: vec![bitmap(4, 4, 9), bitmap(0, 0, 0), bitmap(6, 3, 5)],
        }];
        let sheet = pack(pending, 10.0, vec![3], Some((1.0, 0.5)));
        let sprite = &sheet.sprites[&7];
        assert_eq!((sprite.parts.len(), sprite.kind), (3, Kind::Color));
        assert!((sprite.advance - 3.0).abs() < 1e-6);
        assert_eq!(sprite.parts[1].size, [0.0, 0.0]);
        assert_eq!((sheet.failed_glyphs.as_slice(), sheet.metrics), (&[3u64][..], Some((1.0, 0.5))));
    }

    /// Draws 'a' as a 2×2 square and 'm' as a mark with ink but no advance;
    /// cannot draw 'b'; 'c' is blank but takes room; 'z' is blank and takes none.
    struct FakeFont;

    impl PageGlyphs for FakeFont {
        fn metrics_em(&self) -> (f32, f32) {
            (1.0, 0.5)
        }
        fn is_color(&self) -> bool {
            false
        }
        fn rasterize(&self, ch: char, px_per_em: f32, _: Palette, mono: [u8; 4]) -> Option<crate::glyphs::GlyphImage> {
            let image = |ink: u8, advance: f32| {
                Some(crate::glyphs::GlyphImage { width: 2, height: 2, rgba: vec![ink; 16], advance, left: 0.0, top: 2.0 })
            };
            match ch {
                'a' => image(mono[3], px_per_em / 2.0),
                'm' => image(mono[3], 0.0),
                'c' => image(0, px_per_em / 2.0),
                'z' => Some(crate::glyphs::GlyphImage { width: 0, height: 0, rgba: Vec::new(), advance: 0.0, left: 0.0, top: 0.0 }),
                _ => None,
            }
        }
    }

    #[test]
    fn a_word_is_a_glyph_only_if_all_of_it_draws() {
        let request = |key, code: &str| Request { key, glyph: Some((0, code.into())), text: Some(Text::plain("نص", 0.8)) };
        let codes = ["a", "b", "c", "ab", "aa", "x", "az", "z", "m"];
        let job = Job {
            requests: codes.iter().enumerate().map(|(i, code)| request(i as u64 + 1, code)).collect(),
            fonts: vec![Some(Arc::new(FakeFont))],
            fallback: None,
            ornaments: None,
            px_per_em: 40.0,
            palette: Palette::Light,
        };
        let sheet = build(job);
        let mut drawn: Vec<u64> = sheet.sprites.keys().copied().collect();
        drawn.sort_unstable();
        // Drawn: "a"; "aa" (two parts, right to left by their advances); "az", whose second
        // glyph is blank and takes no room (as 10:1:1's in the tajweed fonts); and "m", a
        // mark with ink and no advance (as 40:77:5's pause mark).
        assert_eq!(drawn, [1, 5, 7, 9]);
        assert!(sheet.sprites[&1].glyph && sheet.sprites[&5].parts.len() == 2);
        assert!((sheet.sprites[&5].advance - 1.0).abs() < 1e-6);
        let blank = &sheet.sprites[&7];
        assert_eq!((blank.parts.len(), blank.parts[1].size, blank.parts[1].advance), (2, [0.0, 0.0], 0.0));
        assert!((blank.advance - 0.5).abs() < 1e-6, "the blank glyph adds no width");
        assert_eq!((sheet.sprites[&9].advance, sheet.sprites[&9].parts[0].size), (0.0, [0.05, 0.05]));
        // Not drawn — undrawable, blank where there is room for a glyph, half drawable, not in
        // the font, nothing but a blank — and reported, so the reader shows their text (or a
        // placeholder) with a mark.
        assert_eq!(sheet.failed_glyphs, [2, 3, 4, 6, 8]);
        assert_eq!(sheet.metrics, Some((1.0, 0.5)));
    }

    #[test]
    fn bitmaps_not_kept_are_drawn_again_the_same() {
        let job = || Job {
            requests: ["a", "aa", "m", "az"].iter().enumerate().map(|(i, code)| Request { key: i as u64, glyph: Some((0, (*code).into())), text: None }).collect(),
            fonts: vec![Some(Arc::new(FakeFont))],
            fallback: None,
            ornaments: None,
            px_per_em: 40.0,
            palette: Palette::Light,
        };
        let kept = build(job());
        let mut builder = Builder::new(job());
        builder.budget = 16; // one 2×2 glyph
        let sheet = loop {
            if let Some(sheet) = builder.step(&crate::task::Deadline::none()) {
                break sheet;
            }
        };
        assert!(kept.rgba.iter().any(|&b| b != 0));
        assert_eq!((&*sheet.rgba, sheet.width, &sheet.sprites), (&*kept.rgba, kept.width, &kept.sprites));
    }

    #[test]
    fn without_fonts_nothing_is_drawn_and_nothing_is_lost() {
        let job = Job {
            requests: vec![Request { key: 1, glyph: Some((0, "x".into())), text: Some(Text::plain("نص", 0.8)) }],
            fonts: vec![None],
            fallback: None,
            ornaments: None,
            px_per_em: 40.0,
            palette: Palette::Light,
        };
        let sheet = build(job);
        // No sprite: the reader draws its placeholder for the word.
        assert!(sheet.sprites.is_empty() && sheet.failed_glyphs.is_empty());
        assert!(sheet.width > 0 && sheet.height > 0);
    }
}
