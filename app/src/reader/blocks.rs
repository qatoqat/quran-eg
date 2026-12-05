//! Per-page state of a reader view: a page's height, its placement and its
//! sprite sheet. Only pages near the viewport have the last two; they are
//! dropped when the page scrolls away.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use egui::{ColorImage, TextureHandle, TextureOptions};
use quran_core::api::{Chapter, Verse};
use quran_core::fonts::FontSet;
use quran_core::glyph::{self, arabic_number};
use quran_core::lists::find_chapter;
use quran_core::mushaf_layout::{Item, PageBlock};
use quran_core::parse::revelation_label;
use quran_core::settings::MUSHAF_LINE;

use super::place::{Placed, label_key, sign_key, word_key};
use crate::arabic::{ArabicFont, BANNER_FRAME_TEXT, Ornaments, banner_name_text};
use crate::glyphs::{PageGlyphs, Palette};
use crate::sheet::{self, Request, Sprite, Text, TextFont};
use crate::task::Deadline;

/// Unicode Bismillah, the last-resort text of the Bismillah line.
const BISMILLAH: &str = "بِسْمِ ٱللَّهِ ٱلرَّحْمَٰنِ ٱلرَّحِيمِ";

/// Sizes of fallback text relative to the glyph em (as in quran-dx's stylesheet).
const QPC_EM: f32 = 0.82;
pub const UTHMANI_EM: f32 = 0.8;
pub const NUMBER_EM: f32 = 0.5;
pub const BANNER_NAME_EM: f32 = 0.6;
pub const BANNER_SIDE_EM: f32 = 0.34;

/// Labels of a surah banner, as parts of its sprite key.
pub mod banner {
    use super::MUSHAF_LINE;

    pub const NAME: usize = 0;
    pub const PLACE: usize = 1;
    /// "آياتها" and the number of verses.
    pub const VERSES: usize = 2;
    pub const COUNT: usize = 3;
    /// The ornamental frame (one for the sheet) and calligraphic name.
    pub const FRAME: usize = 4;
    pub const ORNAMENT_NAME: usize = 5;
    /// The place, "آياتها" and the count as the frame's roundels hold them.
    pub const ROUNDEL_PLACE: usize = 6;
    pub const ROUNDEL_VERSES: usize = 7;
    pub const ROUNDEL_COUNT: usize = 8;

    /// Where things sit inside the frame, as shares of its ink box (measured for
    /// quran-dx from the QUL `header` glyph): the name cartouche in the middle
    /// and the two roundels beside it. The frame is one line tall, `ASPECT` times as wide.
    pub const ASPECT: f32 = 8.05;
    /// Usable inside of the cartouche: `(x0, y0, x1, y1)`.
    pub const CARTOUCHE: (f32, f32, f32, f32) = (0.285, 0.17, 0.715, 0.83);
    /// Roundel centres (left, right) and their common centre line.
    pub const ROUNDEL_X: (f32, f32) = (0.206, 0.793);
    pub const ROUNDEL_Y: f32 = 0.496;
    /// Inner radius of a roundel, as a share of the frame's height.
    pub const ROUNDEL_R: f32 = 0.283;
    /// Size (em) of a roundel's text, its share of the roundel's radius.
    pub const fn roundel_em(share: f32) -> f32 {
        ROUNDEL_R * MUSHAF_LINE * share
    }
    pub const PLACE_SHARE: f32 = 0.66;
    pub const VERSES_SHARE: f32 = 0.44;
}

/// A page of the view: its number and which block of that page it is.
pub type BlockKey = (Option<u16>, u32);

/// What a sheet was (or is being) drawn from.
#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    /// Device pixels per glyph em.
    pub px_per_em: f32,
    pub palette: Palette,
    pub set: FontSet,
    /// Which fonts were there: the page's, page 1's (Bismillah), the fallback
    /// and the banner ornaments.
    pub fonts: [bool; 4],
    /// Changes when the page's words or labels change.
    pub content: u64,
    /// Strength of the reading pointer's glow (0 = none): with it, the sheet
    /// comes with a second, more vivid copy for the pointer's lens.
    pub glow: u8,
}

impl Spec {
    /// Same sheet apart from its resolution.
    pub fn same_but_size(&self, other: &Spec) -> bool {
        Spec { px_per_em: 0.0, ..self.clone() } == Spec { px_per_em: 0.0, ..other.clone() }
    }
}

pub struct LoadedSheet {
    pub spec: Spec,
    pub texture: TextureHandle,
    /// The sheet with more vivid colours, shown inside the pointer's lens (unless `lens` boosts the sheet itself).
    pub vivid: Option<TextureHandle>,
    pub sprites: HashMap<u64, Sprite>,
    /// `(ascent, descent)` of the page font in em.
    pub metrics: Option<(f32, f32)>,
    pub failed_glyphs: Vec<u64>,
    /// Distinguishes this sheet from the one it replaced.
    pub version: u64,
}

/// A finished sheet on its way from the worker thread.
pub struct SheetResult {
    pub key: BlockKey,
    pub spec: Spec,
    pub image: ColorImage,
    pub vivid: Option<ColorImage>,
    pub sprites: HashMap<u64, Sprite>,
    pub metrics: Option<(f32, f32)>,
    pub failed_glyphs: Vec<u64>,
}

pub struct Block {
    pub key: BlockKey,
    pub page: Rc<PageBlock>,
    /// Number of word cells (a page still being loaded grows).
    pub cells: usize,
    /// Measured, or estimated until the page has been laid out. Includes `below`.
    pub height: f32,
    /// Height of the verse translations under the page (0 when they are off).
    pub below: f32,
    pub placed: Option<Placed>,
    pub sheet: Option<LoadedSheet>,
    /// The sheet being drawn on a worker thread, and the flag that calls it off.
    pub job: Option<(Spec, Arc<AtomicBool>)>,
    /// When that sheet was asked for (for the statistics).
    pub asked: web_time::Instant,
    /// Width its widest line needs at scale 1, once known.
    pub natural: Option<f32>,
    /// Since when its sheet has waited for a font on its way (see `scroll::font_wait`).
    pub font_wait: Option<f64>,
    /// When it was first shown, laid out and drawn (it fades in from then); until then it is not painted at all.
    pub shown: Option<f64>,
    /// It has no font to draw a sheet with and none is coming: shown without one.
    pub bare: bool,
    /// The widest line its layout follows, held while it is on screen (see `scroll::held`).
    pub held: Option<Option<f32>>,
    /// The size (device pixels per em) its sheet is wanted at, as of when it was last near the view.
    pub px_per_em: f32,
}

impl Block {
    pub fn new(key: BlockKey, page: Rc<PageBlock>, height: f32) -> Self {
        let cells = cell_count(&page);
        Self { key, page, cells, height, below: 0.0, placed: None, sheet: None, job: None, asked: web_time::Instant::now(), natural: None, font_wait: None, shown: None, bare: false, held: None, px_per_em: 0.0 }
    }

    pub fn has_bismillah(&self) -> bool {
        self.page.items.iter().any(|i| matches!(i, Item::Bismillah { .. }))
    }

    /// Free what only a page near the viewport needs.
    pub fn release(&mut self) {
        self.placed = None;
        self.sheet = None;
        self.shown = None;
        self.cancel_job();
    }

    /// Call off the sheet being drawn (if it hasn't started, it never will).
    pub fn cancel_job(&mut self) {
        if let Some((_, cancelled)) = self.job.take() {
            cancelled.store(true, Ordering::Relaxed);
        }
    }

    pub fn drawing(&self, spec: &Spec) -> bool {
        self.job.as_ref().is_some_and(|(s, _)| s == spec)
    }

    pub fn accept(&mut self, ctx: &egui::Context, result: SheetResult, version: u64) {
        if !self.drawing(&result.spec) {
            return; // released or superseded meanwhile
        }
        self.job = None;
        crate::stats::note(|| {
            let fonts = result.spec.fonts;
            format!("sheet ready: page {:?}, {} sprites, fonts {fonts:?}, {:.1} ms after it was asked for", self.key.0, result.sprites.len(), self.asked.elapsed().as_secs_f64() * 1000.0)
        });
        let name = format!("page-{:?}-{}", self.key.0, self.key.1);
        let texture = ctx.load_texture(name.clone(), result.image, TextureOptions::LINEAR);
        let vivid = result.vivid.map(|image| ctx.load_texture(name + "-vivid", image, TextureOptions::LINEAR));
        self.sheet = Some(LoadedSheet {
            spec: result.spec,
            texture,
            vivid,
            sprites: result.sprites,
            metrics: result.metrics,
            failed_glyphs: result.failed_glyphs,
            version,
        });
    }
}

impl Drop for Block {
    /// A view that is closed or reloaded calls off what was being drawn for it.
    fn drop(&mut self) {
        self.cancel_job();
    }
}

pub fn cell_count(page: &PageBlock) -> usize {
    page.items
        .iter()
        .map(|i| match i {
            Item::Line { cells, .. } | Item::Flow { cells, .. } => cells.len(),
            _ => 0,
        })
        .sum()
}

/// Stable key: page number plus how many earlier blocks had the same page.
pub fn block_key(pages: &[Rc<PageBlock>], i: usize) -> BlockKey {
    let page = pages[i].page;
    (page, pages[..i].iter().filter(|b| b.page == page).count() as u32)
}

/// "مكية" / "مدنية" for the API's `revelation_place`.
fn place_arabic(place: &str) -> Option<&'static str> {
    match revelation_label(place) {
        "Meccan" => Some("مكية"),
        "Medinan" => Some("مدنية"),
        _ => None,
    }
}

/// Everything a page's sheet holds: its words (and the signs of those that have
/// any, on their own, for memorizing), and the labels of its surah banners and
/// Bismillah lines. Font 0 is the page's, font 1 page 1's.
pub fn requests(page: &PageBlock, chapters: &[Chapter], bismillah: Option<&Verse>) -> Vec<Request> {
    let mut out = Vec::new();
    let label = |key, text: String, em| Request { key, glyph: None, text: Some(Text::plain(text, em)) };
    let ornament = |key, text: String, em, font| Request { key, glyph: None, text: Some(Text { text, em, font, fit: None }) };
    // Drawn to fit their place in the frame, and shown at that size: not scaled, not blurred.
    let fitted = |key, text: String, font, fit| Request { key, glyph: None, text: Some(Text { text, em: 1.0, font, fit: Some(fit) }) };
    for item in &page.items {
        match item {
            Item::Line { cells, .. } | Item::Flow { cells, .. } => {
                for c in cells {
                    let text = c.text.as_deref().filter(|t| !t.trim().is_empty()).map(String::from);
                    let em = match (c.qpc, c.is_end) {
                        (true, _) => QPC_EM,
                        (false, true) => NUMBER_EM,
                        (false, false) => UTHMANI_EM,
                    };
                    // An ayah number that is not QPC text is drawn plain, in a ring.
                    let font = if c.is_end && !c.qpc { TextFont::Number } else { TextFont::Fallback };
                    out.push(Request {
                        key: word_key(c.at()),
                        glyph: c.glyph.as_deref().filter(|_| c.page.is_some() && c.page == page.page).map(|g| (0, g.to_string())),
                        text: text.clone().map(|text| Text { text, em, font, fit: None }),
                    });
                    // The word's signs alone, where its text has them: drawn while memorizing hides the word, if the
                    // page font does not draw them apart from its letters.
                    if let Some(text) = text.filter(|_| c.marks.any() && !c.is_end) {
                        out.push(Request { key: sign_key(c.at()), glyph: None, text: Some(Text { text, em, font: TextFont::Signs, fit: None }) });
                    }
                }
            }
            Item::SurahHeader { chapter } => {
                // The printed-mushaf banner: a frame and the calligraphic name (drawn
                // only when the ornament fonts are there)...
                let key = |part| label_key("h", *chapter, part);
                let (x0, y0, x1, y1) = banner::CARTOUCHE;
                let cartouche = [(x1 - x0) * banner::ASPECT * MUSHAF_LINE, (y1 - y0) * MUSHAF_LINE];
                out.push(fitted(label_key("h", 0, banner::FRAME), BANNER_FRAME_TEXT.into(), TextFont::Frame, [f32::MAX, MUSHAF_LINE]));
                out.push(fitted(key(banner::ORNAMENT_NAME), banner_name_text(*chapter), TextFont::Names, cartouche));
                // ...and its labels, for the roundels and for the plain banner.
                let Some(info) = find_chapter(chapters, *chapter) else { continue };
                out.push(label(key(banner::NAME), format!("سورة {}", info.name_arabic), BANNER_NAME_EM));
                let (big, small) = (banner::roundel_em(banner::PLACE_SHARE), banner::roundel_em(banner::VERSES_SHARE));
                if let Some(place) = place_arabic(&info.revelation_place) {
                    out.push(label(key(banner::PLACE), place.to_string(), BANNER_SIDE_EM));
                    out.push(label(key(banner::ROUNDEL_PLACE), place.to_string(), big));
                }
                out.push(label(key(banner::VERSES), "آياتها".into(), BANNER_SIDE_EM));
                out.push(label(key(banner::ROUNDEL_VERSES), "آياتها".into(), small));
                let count = arabic_number(info.verses_count);
                out.push(ornament(key(banner::COUNT), count.clone(), BANNER_SIDE_EM, TextFont::Number));
                out.push(ornament(key(banner::ROUNDEL_COUNT), count, big, TextFont::Number));
            }
            Item::Bismillah { chapter } => {
                // Verse 1:1's four words in the page-1 font, all or none...
                let words = || bismillah.iter().flat_map(|v| &v.words).filter(|w| !w.is_end_marker());
                let glyphs: Vec<String> = words().filter_map(glyph::glyph_code).collect();
                if glyphs.len() == 4 && words().count() == 4 {
                    out.extend(glyphs.into_iter().enumerate().map(|(i, g)| Request {
                        key: label_key("b", *chapter, i),
                        glyph: Some((1, g)),
                        text: None,
                    }));
                }
                // ...else its QPC text without the trailing ayah number, else plain Unicode.
                let qpc = bismillah.and_then(|v| v.qpc_uthmani_hafs.as_deref()).and_then(|t| {
                    let t = t.trim_end().trim_end_matches(|c: char| c.is_numeric()).trim_end();
                    (!t.is_empty()).then(|| t.to_string())
                });
                let (text, em) = qpc.map_or((BISMILLAH.to_string(), UTHMANI_EM), |t| (t, QPC_EM));
                out.push(label(label_key("bt", *chapter, 0), text, em));
            }
        }
    }
    out
}

/// A hash of what [`requests`] depends on besides the words themselves.
pub fn content_stamp(block: &Block, chapters: &[Chapter], bismillah: Option<&Verse>) -> u64 {
    let headers = block.page.items.iter().any(|i| matches!(i, Item::SurahHeader { .. }));
    let mut stamp = block.cells as u64;
    if headers && !chapters.is_empty() {
        stamp |= 1 << 40;
    }
    if block.has_bismillah() && bismillah.is_some() {
        stamp |= 1 << 41;
    }
    stamp
}

pub struct JobInput {
    /// Set when the sheet is no longer wanted (its page scrolled away).
    pub cancelled: Arc<AtomicBool>,
    pub key: BlockKey,
    pub spec: Spec,
    pub requests: Vec<Request>,
    pub fonts: Vec<Option<Arc<dyn PageGlyphs>>>,
    pub fallback: Option<Arc<ArabicFont>>,
    pub ornaments: Option<Arc<Ornaments>>,
}

/// A sheet being drawn off the frame, in steps: the glyphs a few at a time,
/// then the images. Should drawing the glyphs ever die, the page is drawn as
/// text instead and every glyph is reported as failed.
pub struct Drawing {
    cancelled: Arc<AtomicBool>,
    key: BlockKey,
    spec: Spec,
    /// `None` once the glyphs are drawn (or drawing them died).
    builder: Option<sheet::Builder>,
    sheet: Option<sheet::Sheet>,
}

impl Drawing {
    pub fn new(input: JobInput) -> Self {
        let job = sheet::Job {
            requests: input.requests,
            fonts: input.fonts,
            fallback: input.fallback,
            ornaments: input.ornaments,
            px_per_em: input.spec.px_per_em,
            palette: input.spec.palette,
        };
        Self { builder: Some(sheet::Builder::new(job)), cancelled: input.cancelled, key: input.key, spec: input.spec, sheet: None }
    }

    /// Do some of the work. `Some` when done: the result, or `None` if the sheet
    /// was called off (its page scrolled away) meanwhile.
    pub fn step(&mut self, deadline: &Deadline) -> Option<Option<SheetResult>> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Some(None);
        }
        if let Some(builder) = &mut self.builder {
            let drawn = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| builder.step(deadline)));
            self.sheet = match drawn {
                Ok(sheet) => sheet,
                Err(_) => {
                    eprintln!("quran-eg: drawing page {:?} with its font failed; showing its text", self.key.0);
                    let plain = self.builder.take()?.into_plain_job();
                    let failed = plain.requests.iter().filter(|r| r.glyph.is_some()).map(|r| r.key).collect();
                    let mut sheet = sheet::build(plain);
                    sheet.failed_glyphs = failed;
                    Some(sheet)
                }
            };
            // (Not drawn yet: more in the next step.)
            self.sheet.as_ref()?;
            self.builder = None;
            // In a browser the images are made in a step of their own.
            if deadline.expired() {
                return None;
            }
        }
        let sheet = self.sheet.take()?;
        // The lens's copy, if the pointer glows, the page has colours of its own and no shader boosts them.
        let colourful = sheet.sprites.values().any(|s| s.kind == sheet::Kind::Color);
        let image = crate::sheet::image(sheet.width, sheet.height, sheet.rgba);
        let vivid = (self.spec.glow > 0 && colourful && !super::lens::ready()).then(|| {
            let boost = crate::pointer::boost(self.spec.glow);
            let pixels = image.pixels.iter().map(|c| {
                let [r, g, b, a] = crate::pointer::boosted(c.to_array(), boost);
                egui::Color32::from_rgba_premultiplied(r, g, b, a)
            });
            ColorImage::new(image.size, pixels.collect())
        });
        Some(Some(SheetResult {
            key: self.key,
            spec: self.spec.clone(),
            vivid,
            image,
            sprites: sheet.sprites,
            metrics: sheet.metrics,
            failed_glyphs: sheet.failed_glyphs,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::verse;
    use super::*;
    use quran_core::mushaf_layout::{Trim, build_layout};
    use quran_core::view::WordRef;
    use serde_json::json;

    fn chapter(id: u16) -> Chapter {
        serde_json::from_value(json!({
            "id": id, "revelation_place": "madinah", "revelation_order": 1, "bismillah_pre": true,
            "name_simple": "Al-Baqarah", "name_complex": "Al-Baqarah", "name_arabic": "البقرة",
            "verses_count": 286, "translated_name": { "name": "The Cow" }
        }))
        .unwrap()
    }

    #[test]
    fn a_sheet_asks_for_every_word_and_label_of_its_page() {
        // 111:5 ends page 603; 112:1 (4 words) and 112:2 (2 words) are on page 604.
        let layout = build_layout(&[verse("111:5", 603, 15), verse("112:1", 604, 2), verse("112:2", 604, 3)], Trim::default());
        assert_eq!(layout.pages.len(), 2);
        assert_eq!(block_key(&layout.pages, 1), (Some(604), 0));
        let page = &layout.pages[1];
        assert_eq!(cell_count(page), 8);

        let all = requests(page, &[chapter(112)], None);
        // The banner's frame and name ornaments, its four labels and the roundels' three; the Bismillah's text; eight cells.
        assert_eq!(all.len(), 18);
        let words: Vec<&Request> = all.iter().filter(|r| r.glyph.is_some()).collect();
        assert_eq!(words.len(), 8);
        assert!(words.iter().all(|r| r.glyph.as_ref().unwrap().0 == 0 && r.text.is_some()));
        assert_eq!(words[0].key, word_key(WordRef { chapter: 112, verse: 1, word: 1 }));
        let texts: Vec<(&str, TextFont)> =
            all.iter().filter(|r| r.glyph.is_none()).filter_map(|r| r.text.as_ref()).map(|t| (t.text.as_str(), t.font)).collect();
        assert_eq!(
            texts,
            [
                ("header", TextFont::Frame),
                ("surah112 surah-icon", TextFont::Names),
                ("سورة البقرة", TextFont::Fallback),
                ("مدنية", TextFont::Fallback),
                ("مدنية", TextFont::Fallback),
                ("آياتها", TextFont::Fallback),
                ("آياتها", TextFont::Fallback),
                // The count is a plain number, not the text face's ayah medallion.
                ("٢٨٦", TextFont::Number),
                ("٢٨٦", TextFont::Number),
                (BISMILLAH, TextFont::Fallback),
            ]
        );
        // Keys are unique: no word can take another's sprite.
        let mut keys: Vec<u64> = all.iter().map(|r| r.key).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), all.len());
        // The frame and the name are drawn to fit their places: one line tall, the cartouche.
        let fit = |i: usize| all.iter().filter(|r| r.glyph.is_none()).nth(i).and_then(|r| r.text.as_ref()?.fit);
        assert_eq!(fit(0).map(|f| f[1]), Some(quran_core::settings::MUSHAF_LINE));
        assert!(fit(1).is_some() && fit(2).is_none());

        // Without the chapter list the banner has no labels yet; the stamp changes when it arrives.
        assert_eq!(requests(page, &[], None).len(), 11);
        let block = Block::new((Some(604), 0), page.clone(), 100.0);
        assert_ne!(content_stamp(&block, &[], None), content_stamp(&block, &[chapter(112)], None));
    }

    #[test]
    fn a_word_with_signs_has_them_on_their_own_too() {
        let mut v = verse("2:2", 2, 3);
        v.qpc_uthmani_hafs = Some("ذَٰلِكَ ٱلۡكِتَٰبُ لَا رَيۡبَۛ فِيهِۛ هُدٗى لِّلۡمُتَّقِينَ\u{a0}٢".into());
        let layout = build_layout(&[v], Trim::default());
        let all = requests(&layout.pages[0], &[], None);
        let signs: Vec<(u64, &str, TextFont)> = all
            .iter()
            .filter(|r| r.glyph.is_none())
            .filter_map(|r| r.text.as_ref().map(|t| (r.key, t.text.as_str(), t.font)))
            .filter(|r| r.2 == TextFont::Signs)
            .collect();
        // The muʿānaqa dots of رَيۡبَۛ and فِيهِۛ, each from the word's text (as big as the word's text).
        assert_eq!(signs, [
                (sign_key(WordRef { chapter: 2, verse: 2, word: 4 }), "رَيۡبَۛ", TextFont::Signs),
                (sign_key(WordRef { chapter: 2, verse: 2, word: 5 }), "فِيهِۛ", TextFont::Signs)
            ]);
        assert_eq!(all.len(), 8 + 2, "every word, and the two signs");
    }

    #[test]
    fn bismillah_uses_verse_one_glyphs_when_it_has_all_four() {
        let layout = build_layout(&[verse("112:1", 604, 2)], Trim::default());
        let mut first = verse("1:1", 1, 2);
        first.qpc_uthmani_hafs = Some("بِسۡمِ ٱللَّهِ ٱلرَّحۡمَٰنِ ٱلرَّحِيمِ ١".into());
        let all = requests(&layout.pages[0], &[], Some(&first));
        let glyphs: Vec<&Request> = all.iter().filter(|r| r.glyph.as_ref().is_some_and(|g| g.0 == 1)).collect();
        assert_eq!(glyphs.len(), 4);
        let text = all.iter().find(|r| r.key == label_key("bt", 112, 0)).unwrap();
        assert_eq!(text.text.as_ref().map(|t| t.text.as_str()), Some("بِسۡمِ ٱللَّهِ ٱلرَّحۡمَٰنِ ٱلرَّحِيمِ"), "the ayah number is dropped");
    }
}
