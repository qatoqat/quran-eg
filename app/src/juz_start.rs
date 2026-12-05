//! The first verse of each juz, for the juz tiles: fetched once, drawn into one texture with the reader's mushaf
//! glyphs (tajweed colours in the theme's palette, with the V4 fonts) once their page fonts are all there, and faded
//! in; as plain text only where a page font failed. A tile shows whole words only.
//!
//! Each juz starts on its own page, so drawing them takes up to 30 page fonts: asked for only while the list is on
//! screen, and let go as soon as the texture is drawn with them (as the reader does with its pages').

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use egui::{Color32, ColorImage, Mesh, Rect, Shape, TextureHandle, TextureOptions, Ui, epaint::Vertex, pos2, vec2};
use quran_core::api::{Verse, VerseQuery};
use quran_core::fonts::FontSet;
use quran_core::glyph::glyph_code;
use quran_core::lists::juz_start;
use quran_core::settings::{self, MushafFont};

use crate::glyphs::{PageGlyphs, Palette};
use crate::reader::{Env, LOOSE_GAP, UTHMANI_EM};
use crate::remote::RETRY_AFTER;
use crate::sheet::{self, Kind, Request, Sprite, Text};
use crate::task::{self, Poll};

/// Size of the verse text for an Arabic text setting, in points: half the reader's.
pub fn size(arabic_font_scale: u8) -> f32 {
    settings::mushaf_em(arabic_font_scale) / 2.0
}
/// Words kept of each verse: more than any tile shows.
const WORDS: usize = 9;
/// The fade at the end of a line that does not fit, as a share of the tile's width.
const FADE: f32 = 0.15;
/// A request's key: the juz in the high bits, the word (or [`PLAIN`]) in the low ones.
const PLAIN: u64 = 0xff;

fn key(juz: u8, word: u64) -> u64 {
    u64::from(juz) << 8 | word
}

/// What is shown of a juz's first verse.
#[derive(Debug, Clone, PartialEq, Default)]
struct Start {
    /// Its first words' text, to show while (or if) the page font is not there.
    text: String,
    /// The page its words are drawn from, if any has a glyph.
    page: Option<u16>,
    /// Its first words on that page, each glyph code with its text: up to the first that has no glyph.
    words: Vec<(String, Option<String>)>,
}

/// The query for a juz's first verse: its text, and its words' glyph codes for the reader's mushaf font.
fn query(font: MushafFont) -> VerseQuery {
    let strings = |v: &[&str]| v.iter().map(|s| s.to_string()).collect();
    VerseQuery {
        words: true,
        translations: Vec::new(),
        fields: strings(&["text_uthmani"]),
        word_fields: strings(&["code_v2", "v2_page", "page_number", "text_uthmani"]),
        translation_fields: Vec::new(),
        mushaf: Some(font.mushaf_id()),
        ..VerseQuery::default()
    }
}

/// What a tile shows of `verse`: its first [`WORDS`] words (the ayah's end marker among them if the verse is that
/// short), as glyphs from the page of the first, as far as they have one there.
fn start_of(verse: &Verse) -> Start {
    let text = verse.text_uthmani.as_deref().unwrap_or_default().split_whitespace().take(WORDS).collect::<Vec<_>>().join(" ");
    let page = verse.words.first().and_then(|w| w.page_number).or(verse.page_number);
    let words: Vec<_> = verse
        .words
        .iter()
        .take(WORDS)
        .take_while(|w| w.page_number.is_none_or(|p| Some(p) == page))
        .map_while(|w| Some((glyph_code(w)?, w.text_uthmani.as_deref().filter(|t| !t.trim().is_empty()).map(String::from))))
        .collect();
    Start { text, page: page.filter(|_| !words.is_empty()), words }
}

/// What a texture was drawn for: when any of it changes, it is drawn again.
#[derive(Debug, Clone, PartialEq)]
struct Stamp {
    verses: usize,
    size: f32,
    pixels_per_point: f32,
    set: FontSet,
    palette: Palette,
    fallback: bool,
    /// The ajzāʾ drawn with glyphs, in order.
    glyphs: Vec<u8>,
}

struct Drawn {
    stamp: Stamp,
    image: ColorImage,
    sprites: HashMap<u64, Sprite>,
    metrics: Option<(f32, f32)>,
    /// Of each juz drawn with glyphs, how many words.
    words: HashMap<u8, usize>,
}

struct Loaded {
    stamp: Stamp,
    texture: TextureHandle,
    sprites: HashMap<u64, Sprite>,
    metrics: Option<(f32, f32)>,
    words: HashMap<u8, usize>,
}

#[derive(Default)]
pub struct JuzStarts {
    /// The mushaf font the verses were asked for (their glyph codes and pages are its).
    asked: Option<MushafFont>,
    pending: Vec<(u8, Receiver<Option<Start>>)>,
    starts: HashMap<u8, Start>,
    failed_at: Option<f64>,
    job: Option<(Stamp, Receiver<Drawn>)>,
    /// The page fonts the job draws with, to let go once it is drawn.
    used: Vec<u16>,
    sheet: Option<Loaded>,
    /// When the verses first showed (they fade in from then), in `egui` time.
    shown_at: f64,
    /// Between words, in glyph em.
    gap: f32,
}

/// The verses fade in over this long (seconds) once drawn, as the reader's pages do.
const FADE_IN: f64 = 0.15;

impl JuzStarts {
    /// Free the texture (the list is not on screen), and the page fonts it was being drawn with.
    pub fn release(&mut self, fonts: &mut crate::fonts::FontStore) {
        self.sheet = None;
        self.job = None;
        self.let_go(fonts);
    }

    /// Let go of the page fonts the texture was drawn with (but page 1's, which the reader keeps for its Bismillah).
    fn let_go(&mut self, fonts: &mut crate::fonts::FontStore) {
        let used = std::mem::take(&mut self.used);
        if !used.is_empty() {
            fonts.retain_pages(|_, page| page == 1 || !used.contains(&page));
        }
    }

    /// Ask for the verses (once; again after a failure or for another mushaf font), and draw them when they are all there.
    pub fn ensure(&mut self, ui: &Ui, env: &mut Env<'_>) {
        if env.juzs.is_empty() {
            return;
        }
        let now = ui.input(|i| i.time);
        let font = env.settings.mushaf_font;
        if self.asked.is_some_and(|f| f != font) {
            // Other glyph codes and pages: asked for again, the old ones shown meanwhile.
            self.starts.clear();
            self.pending.clear();
            self.asked = None;
        }
        if self.failed_at.is_some_and(|at| now - at >= RETRY_AFTER) {
            self.asked = None;
        }
        if self.asked.is_none() {
            self.asked = Some(font);
            self.failed_at = None;
            let query = query(font);
            for juz in env.juzs.iter().filter(|j| !self.starts.contains_key(&j.juz_number)) {
                let Some((chapter, verse)) = juz_start(juz) else { continue };
                let call = env.client.verse_by_key_call(&format!("{chapter}:{verse}"), &query);
                let rx = crate::net::call(ui.ctx(), call, |answer| answer.ok().map(|v| start_of(&v)));
                self.pending.push((juz.juz_number, rx));
            }
        }
        let mut failed = false;
        self.pending.retain(|(n, rx)| match task::poll(rx) {
            Poll::Pending => true,
            Poll::Done(Some(start)) => {
                self.starts.insert(*n, start);
                false
            }
            Poll::Done(None) | Poll::Lost => {
                failed = true;
                false
            }
        });
        if failed && self.pending.is_empty() {
            self.failed_at = Some(now);
        }
        self.gap = settings::word_gap(env.settings.word_spacing) + LOOSE_GAP;
        self.draw(ui, env);
    }

    fn draw(&mut self, ui: &Ui, env: &mut Env<'_>) {
        if let Some(Poll::Done(drawn)) = self.job.as_ref().map(|(_, rx)| task::poll(rx)) {
            self.job = None;
            let texture = ui.ctx().load_texture("juz-starts", drawn.image, TextureOptions::LINEAR);
            if self.sheet.is_none() {
                // Shown for the first time: fades in. Drawn again (theme, size): just changes.
                self.shown_at = ui.input(|i| i.time);
            }
            self.sheet = Some(Loaded { stamp: drawn.stamp, texture, sprites: drawn.sprites, metrics: drawn.metrics, words: drawn.words });
            // In the texture now: the fonts are not needed until it is drawn again.
            self.let_go(env.fonts);
        }
        if self.job.is_some() || !self.pending.is_empty() || self.starts.is_empty() {
            return;
        }
        let set = FontSet::of(env.settings.mushaf_font);
        // Which ajzāʾ have their page font: those the texture has with glyphs (their fonts let go since, but had
        // again to draw it anew), and those whose font is loaded. Asking for the others loads them.
        let had: &[u8] = self.sheet.as_ref().filter(|s| s.stamp.set == set).map_or(&[], |s| &s.stamp.glyphs);
        let mut glyphs = Vec::new();
        let mut waiting = false;
        let mut ns: Vec<u8> = self.starts.keys().copied().collect();
        ns.sort_unstable();
        for &n in &ns {
            let Some(page) = self.starts[&n].page else { continue };
            let kept = had.contains(&n) && !env.fonts.page_failed(set, page);
            if kept || env.fonts.page(set, page).is_some() {
                glyphs.push(n);
            } else if !env.fonts.page_failed(set, page) {
                waiting = true;
            }
        }
        let fallback = env.fonts.fallback();
        let stamp = Stamp {
            verses: self.starts.len(),
            size: size(env.settings.arabic_font_scale),
            pixels_per_point: ui.ctx().pixels_per_point(),
            set,
            // A single-colour font has no palettes: the tile tints it when drawn.
            palette: if set.coloured() { env.colors.glyphs } else { Palette::Light },
            fallback: fallback.is_some(),
            glyphs,
        };
        if self.sheet.as_ref().is_some_and(|s| s.stamp == stamp) {
            return;
        }
        // Fonts still on their way: nothing is drawn (what is shown, if anything, stays) until they are all there or
        // failed; then the verses are drawn once, and fade in. Text only stands in for a font that failed.
        if waiting {
            return;
        }
        if stamp.glyphs.is_empty() && fallback.is_none() {
            return; // nothing to draw with yet
        }
        // A font let go is loaded again first (from the disk cache), the old texture shown meanwhile.
        let mut fonts: Vec<(u16, Arc<dyn PageGlyphs>)> = Vec::new();
        let mut missing = false;
        for n in &stamp.glyphs {
            let page = self.starts[n].page.unwrap_or_default();
            if fonts.iter().any(|(p, _)| *p == page) {
                continue;
            }
            match env.fonts.page(set, page) {
                Some(font) => fonts.push((page, font)),
                None => missing = true,
            }
        }
        if missing {
            return;
        }
        let (requests, words) = requests(&self.starts, &stamp.glyphs, &fonts);
        self.used = fonts.iter().map(|(p, _)| *p).collect();
        let job = sheet::Job {
            requests,
            fonts: fonts.into_iter().map(|(_, f)| Some(f)).collect(),
            fallback,
            ornaments: None,
            px_per_em: stamp.size * stamp.pixels_per_point,
            palette: stamp.palette,
        };
        let drawn_for = stamp.clone();
        let rx = task::run(task::Pool::Draw, ui.ctx(), move || {
            let sheet = sheet::build(job);
            let image = sheet::image(sheet.width, sheet.height, sheet.rgba);
            Drawn { stamp: drawn_for, image, sprites: sheet.sprites, metrics: sheet.metrics, words }
        });
        self.job = Some((stamp, rx));
    }

    /// The verse of juz `n` at `size` points, from the right of `room`: as many whole words as fit (text, where a
    /// font failed, fades out at the left end instead). Single-colour glyphs and text are drawn in `color`; tajweed
    /// glyphs in their own colours. It fades in the first time it shows.
    pub fn paint(&self, ui: &Ui, n: u8, room: Rect, size: f32, color: Color32) {
        let Some(sheet) = &self.sheet else { return };
        let now = ui.input(|i| i.time);
        let appear = ((now - self.shown_at) / FADE_IN).clamp(0.0, 1.0);
        if appear < 1.0 {
            ui.ctx().request_repaint();
        }
        let appear = (1.0 - (1.0 - appear).powi(2)) as f32; // ease out
        let ppp = ui.ctx().pixels_per_point();
        let snap = |v: f32| (v * ppp).round() / ppp;
        // The sprites, each with its right end from the right of the room, and the baseline.
        let mut line: Vec<(&Sprite, f32)> = Vec::new();
        let (baseline, text) = match sheet.words.get(&n) {
            Some(&count) => {
                let mut width = 0.0;
                for i in 0..count as u64 {
                    let Some(sprite) = sheet.sprites.get(&key(n, i)) else { continue };
                    if !line.is_empty() {
                        width += self.gap * size;
                    }
                    line.push((sprite, width));
                    width += sprite.advance * size;
                }
                // As the reader sets a mushaf line, in a line's height centred in the room.
                (crate::reader::baseline(room.center().y - size * settings::MUSHAF_LINE / 2.0, size, sheet.metrics), false)
            }
            None => {
                let Some(sprite) = sheet.sprites.get(&key(n, PLAIN)) else { return };
                line.push((sprite, 0.0));
                (room.center().y + size * 0.3, true)
            }
        };
        // A sprite's images where they are drawn.
        let images = |sprite: &Sprite, offset: f32| {
            let mut pen = room.right() - offset;
            let mut out = Vec::new();
            for part in &sprite.parts {
                pen -= part.advance * size;
                if part.size[0] > 0.0 && part.size[1] > 0.0 {
                    let min = pos2(snap(pen + part.left * size), snap(baseline - part.top * size));
                    out.push((part.uv, Rect::from_min_size(min, vec2(part.size[0], part.size[1]) * size)));
                }
            }
            out
        };
        let fade = (room.width() * FADE).max(1.0);
        let over = text && line.first().is_some_and(|(s, _)| s.advance * size > room.width());
        let mut mesh = Mesh::with_texture(sheet.texture.id());
        for (sprite, offset) in line {
            let parts = images(sprite, offset);
            // Words: only whole ones; the first that would be cut ends the line.
            if !text && parts.iter().any(|(_, image)| image.left() < room.left() - 0.5) {
                break;
            }
            let ink = match sprite.kind {
                Kind::Mask => color,
                Kind::Color => Color32::WHITE,
            }
            .gamma_multiply(appear);
            let tint = |x: f32| if over { ink.gamma_multiply(((x - room.left()) / fade).clamp(0.0, 1.0)) } else { ink };
            for (uv, image) in parts {
                if image.right() < room.left() {
                    continue;
                }
                let (u, v) = ([uv[0], uv[2]], [uv[1], uv[3]]);
                let at = mesh.vertices.len() as u32;
                for (x, y, i, j) in [(image.left(), image.top(), 0, 0), (image.right(), image.top(), 1, 0), (image.right(), image.bottom(), 1, 1), (image.left(), image.bottom(), 0, 1)] {
                    mesh.vertices.push(Vertex { pos: pos2(x, y), uv: pos2(u[i], v[j]), color: tint(x) });
                }
                mesh.indices.extend([at, at + 1, at + 2, at, at + 2, at + 3]);
            }
        }
        // Cut off at the room's sides only: marks may rise a little above a mushaf line, as in the reader.
        let clip = Rect::from_x_y_ranges(room.x_range(), room.top() - size * 0.5..=room.bottom() + size * 0.5);
        ui.painter().with_clip_rect(clip).add(Shape::mesh(mesh));
    }
}

/// What to draw: the words of the ajzāʾ in `glyphs` from their page's font in `fonts` (each with its text, should
/// its glyph not draw), the others as text; and how many words each of the first has.
fn requests(starts: &HashMap<u8, Start>, glyphs: &[u8], fonts: &[(u16, Arc<dyn PageGlyphs>)]) -> (Vec<Request>, HashMap<u8, usize>) {
    let glyphs: HashSet<u8> = glyphs.iter().copied().collect();
    let mut requests = Vec::new();
    let mut words = HashMap::new();
    for (&n, start) in starts {
        let font = start.page.filter(|_| glyphs.contains(&n)).and_then(|page| fonts.iter().position(|(p, _)| *p == page));
        match font {
            Some(font) => {
                words.insert(n, start.words.len());
                requests.extend(start.words.iter().enumerate().map(|(i, (code, text))| Request {
                    key: key(n, i as u64),
                    glyph: Some((font, code.clone())),
                    text: text.clone().map(|t| Text::plain(t, UTHMANI_EM)),
                }));
            }
            None if !start.text.is_empty() => requests.push(Request { key: key(n, PLAIN), glyph: None, text: Some(Text::plain(start.text.clone(), 1.0)) }),
            None => {}
        }
    }
    (requests, words)
}

#[cfg(test)]
mod tests {
    use super::*;
    use quran_core::api::{CharType, Word};

    fn word(position: u16, page: u16, code: Option<&str>, kind: CharType) -> Word {
        Word {
            position,
            page_number: Some(page),
            v2_page: Some(page),
            code_v2: code.map(Into::into),
            text_uthmani: Some(format!("w{position}").into()),
            char_type_name: kind,
            ..Word::default()
        }
    }

    fn verse(words: Vec<Word>) -> Verse {
        let text = (1..=12).map(|i| format!("w{i}")).collect::<Vec<_>>().join(" ");
        Verse {
            id: 1,
            verse_number: 1,
            verse_key: "2:142".into(),
            page_number: Some(22),
            juz_number: None,
            hizb_number: None,
            rub_el_hizb_number: None,
            sajdah_number: None,
            text_uthmani: Some(text),
            text_indopak: None,
            text_imlaei: None,
            qpc_uthmani_hafs: None,
            words,
            translations: Vec::new(),
        }
    }

    #[test]
    fn the_query_asks_for_the_glyphs_of_the_readers_font() {
        let q = query(MushafFont::TajweedV4);
        assert!(q.words && q.translations.is_empty());
        assert_eq!(q.mushaf, Some(MushafFont::TajweedV4.mushaf_id()));
        assert_eq!(q.word_fields, ["code_v2", "v2_page", "page_number", "text_uthmani"]);
        assert_eq!(query(MushafFont::MadaniV2).mushaf, Some(MushafFont::MadaniV2.mushaf_id()));
    }

    #[test]
    fn a_start_keeps_the_first_words_on_its_page() {
        // Twelve words: nine kept, as text and as glyphs.
        let long = verse((1..=12).map(|i| word(i, 22, Some("\u{fb51}"), CharType::Word)).collect());
        let start = start_of(&long);
        assert_eq!((start.page, start.words.len()), (Some(22), WORDS));
        assert_eq!(start.text.split(' ').count(), WORDS);
        assert_eq!(start.words[0], ("\u{fb51}".to_string(), Some("w1".to_string())));

        // A short verse: its end marker is one of its words.
        let short = verse(vec![word(1, 5, Some("a"), CharType::Word), word(2, 5, Some("b"), CharType::Word), word(3, 5, Some("c"), CharType::End)]);
        assert_eq!(start_of(&short).words.iter().map(|w| w.0.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);

        // Up to the first word on another page, or without a glyph.
        let turns = verse(vec![word(1, 5, Some("a"), CharType::Word), word(2, 6, Some("b"), CharType::Word)]);
        assert_eq!(start_of(&turns).words.len(), 1);
        let gap = verse(vec![word(1, 5, Some("a"), CharType::Word), word(2, 5, None, CharType::Word), word(3, 5, Some("c"), CharType::Word)]);
        assert_eq!(start_of(&gap).words.len(), 1);

        // No glyphs at all: text only, from no page.
        let plain = start_of(&verse(vec![word(1, 5, None, CharType::Word)]));
        assert_eq!((plain.page, plain.words.len(), plain.text.is_empty()), (None, 0, false));
        assert_eq!(start_of(&verse(Vec::new())).page, None);
    }

    struct NoFont;

    impl PageGlyphs for NoFont {
        fn metrics_em(&self) -> (f32, f32) {
            (1.0, 0.5)
        }
        fn is_color(&self) -> bool {
            true
        }
        fn rasterize(&self, _: char, _: f32, _: Palette, _: [u8; 4]) -> Option<crate::glyphs::GlyphImage> {
            None
        }
    }

    #[test]
    fn requests_draw_glyphs_where_the_font_is_and_text_elsewhere() {
        let glyphed = Start { text: "a b".into(), page: Some(22), words: vec![("x".into(), Some("a".into())), ("y".into(), None)] };
        let no_font = Start { page: Some(40), ..glyphed.clone() };
        let plain = Start { text: "c d".into(), page: None, words: Vec::new() };
        let starts = HashMap::from([(2, glyphed), (3, no_font), (4, plain), (5, Start::default())]);
        let fonts: Vec<(u16, Arc<dyn PageGlyphs>)> = vec![(22, Arc::new(NoFont))];
        let (mut requests, words) = requests(&starts, &[2], &fonts);
        requests.sort_by_key(|r| r.key);
        assert_eq!(words, HashMap::from([(2, 2)]));
        let keys: Vec<u64> = requests.iter().map(|r| r.key).collect();
        assert_eq!(keys, [key(2, 0), key(2, 1), key(3, PLAIN), key(4, PLAIN)]);
        assert_eq!(requests[0].glyph, Some((0, "x".to_string())));
        assert_eq!(requests[0].text, Some(Text::plain("a", UTHMANI_EM)));
        assert_eq!(requests[1].text, None);
        assert_eq!(requests[2].text, Some(Text::plain("a b", 1.0)));
    }
}
