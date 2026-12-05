//! A reader view run without a window or a network: verses made up on real
//! verse keys go in, frames are run, and what the view holds is checked.

use egui::{Pos2, RawInput, Rect, vec2};
use quran_core::api::{Client, Pagination, Verse, VersesResponse};
use quran_core::feed::{Feed, VerseSource};
use quran_core::mushaf_layout::{Item, LineAlign};
use quran_core::parse::VerseSpan;
use quran_core::settings::Settings;
use quran_core::view::{View, WordRef};
use serde_json::json;

use super::blocks::cell_count;
use super::place::Mode;
use super::{Env, Reader};
use crate::fonts::FontStore;
use crate::theme::Colors;

/// A verse on one line, with as many words as it really has (the layout
/// checks word counts against the reference tables).
pub fn verse(key: &str, page: u16, line: u16) -> Verse {
    let (c, n) = key.split_once(':').unwrap();
    let (c, n): (u16, u16) = (c.parse().unwrap(), n.parse().unwrap());
    let count = quran_core::reference::words_in(c, n).unwrap() as u16;
    let word = |pos: u16, kind: &str| {
        json!({ "id": pos, "position": pos, "char_type_name": kind, "text_uthmani": "نص",
                "code_v2": char::from_u32(0xfc40 + u32::from(pos)).unwrap().to_string(),
                "translation": { "text": "a meaning" },
                "page_number": page, "line_number": line, "v2_page": page })
    };
    let mut words: Vec<_> = (1..=count).map(|pos| word(pos, "word")).collect();
    words.push(word(count + 1, "end"));
    serde_json::from_value(json!({
        "id": 1, "verse_number": n, "verse_key": key, "text_uthmani": "نص", "words": words
    }))
    .unwrap()
}

/// Verses 2:1-2:60, one per line, fifteen lines to a page: pages 3-6 (every
/// line of pages 1 and 2 is centred, as printed).
fn sixty_verses() -> Vec<Verse> {
    (0..60u16).map(|i| verse(&format!("2:{}", i + 1), 3 + i / 15, 1 + i % 15)).collect()
}

struct Bench {
    ctx: egui::Context,
    settings: Settings,
    colors: Colors,
    fonts: FontStore,
    client: Client,
    reader: Reader,
}

impl Bench {
    /// A surah view holding `verses`, with no font source at all.
    fn new(verses: Vec<Verse>) -> Self {
        let ctx = egui::Context::default();
        let settings = Settings::default();
        let colors = Colors::of(&settings, false);
        let mut fonts = FontStore::new(&ctx, Vec::new(), None);
        // Every font is asked for and has failed before the first frame: pages wait for no font on its way.
        let set = quran_core::fonts::FontSet::of(settings.mushaf_font);
        let _ = (fonts.fallback(), fonts.ornaments(), (1..=8).map(|page| fonts.page(set, page)).count());
        for _ in 0..1000 {
            fonts.poll();
            if !fonts.loading(true, true) && (1..=8).all(|page| !fonts.page_loading(set, page)) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        // Nothing listens here: a request that slipped through would fail at once.
        let client = Client::new("http://127.0.0.1:9");
        let total = verses.len() as u32;
        let response = VersesResponse {
            verses,
            pagination: Pagination { per_page: 50, current_page: 1, next_page: None, total_pages: 1, total_records: total },
        };
        let env = Env { settings: &settings, colors: &colors, fonts: &mut fonts, chapters: &[], juzs: &[], client: &client, bismillah: None, lens: None };
        // The range the verses cover, so the view is complete.
        let span = Some(VerseSpan { from: 1, to: total as u16 });
        let view = View::Surah { chapter: 2, span };
        let mut reader = Reader::closed(view, Feed::new(VerseSource::Chapter { chapter: 2, span }), &env);
        reader.feed.merge(1, response);
        reader.rebuild(&env);
        Self { ctx, settings, colors, fonts, client, reader }
    }

    /// Run `count` frames of a 1000 × 800 window.
    fn frames(&mut self, count: usize) {
        for _ in 0..count {
            self.frame(Vec::new());
        }
    }

    /// One frame with these input events; what it painted.
    fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        {
            let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0))), events, ..Default::default() };
            let mut output = self.ctx.run_ui(input, |ui| {
                self.fonts.poll();
                let mut env = Env {
                    settings: &self.settings,
                    colors: &self.colors,
                    fonts: &mut self.fonts,
                    chapters: &[],
                    juzs: &[],
                    client: &self.client,
                    bismillah: None,
                    lens: None,
                };
                self.reader.ui(ui, &mut env);
            });
            // No renderer takes the textures here.
            output.textures_delta.clear();
            output
        }
    }

    /// A click at `at` (pressed one frame, let go the next).
    fn click(&mut self, at: Pos2) {
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        self.frame(vec![egui::Event::PointerMoved(at), button(true)]);
        self.frame(vec![button(false)]);
        self.frames(2);
    }

    fn placed(&self) -> Vec<usize> {
        self.reader.blocks.iter().enumerate().filter(|(_, b)| b.placed.is_some()).map(|(i, _)| i).collect()
    }
}

#[test]
fn every_word_gets_a_place_on_its_line_even_without_any_font() {
    let mut bench = Bench::new(sixty_verses());
    bench.frames(3);
    assert_eq!(bench.reader.blocks.len(), 4);
    assert_eq!(bench.placed(), [0], "only the page at the viewport is laid out");

    let block = &bench.reader.blocks[0];
    let placed = block.placed.as_ref().unwrap();
    assert_eq!(placed.word_count, cell_count(&block.page));
    assert_eq!(placed.word_count, block.cells);
    // Banner, Bismillah, then the fifteen lines, top to bottom without overlap.
    assert_eq!(placed.rows.len(), block.page.items.len());
    assert_eq!(placed.rows.len(), 17);
    for pair in placed.rows.windows(2) {
        assert!(pair[0].height > 0.0 && (pair[0].y + pair[0].height - pair[1].y).abs() < 0.01);
    }
    let metrics = bench.reader.metrics_now(&bench.settings, &bench.colors);
    let line_width = metrics.line_width;
    let (mut fitting, mut squeezed, mut packed) = (0, 0, 0);
    for row in placed.rows.iter().filter(|r| r.is_text()) {
        let Item::Line { cells, align, .. } = &block.page.items[row.item] else { panic!("a line") };
        let words = row.words();
        assert_eq!(words.len(), cells.len(), "line {}", row.item);
        let needs: f32 = words.iter().map(|w| w.width).sum::<f32>() + (words.len() - 1) as f32 * metrics.word_gap;
        for (i, word) in words.iter().enumerate() {
            // No font can come: a marked box stands for the word, with its meaning under it.
            assert_eq!(word.mode, Mode::Placeholder);
            assert!(word.meaning.is_some() && word.width > 0.0);
            assert_eq!(word.cell, Some((row.item, i)));
            // In reading order from the right, each word's middle inside the line.
            let middle = word.x + word.width / 2.0;
            assert!((0.0..=line_width).contains(&middle), "line {}: {middle}", row.item);
            assert!(i == 0 || middle < words[i - 1].x + words[i - 1].width / 2.0);
        }
        if *align != LineAlign::Justify {
            // Fewer words than the mushaf prints there (these made-up verses' first and last line): packed.
            packed += 1;
        } else if needs <= line_width {
            // A full line that fits runs edge to edge, its words apart.
            fitting += 1;
            assert!((words[0].x + words[0].width - line_width).abs() < 0.01);
            assert!(words.last().unwrap().x.abs() < 0.01);
            assert!(words.windows(2).all(|w| w[1].x + w[1].width <= w[0].x - metrics.word_gap + 0.01));
        } else {
            // (A whole long verse on one line, as only this test has: squeezed in, not cut.)
            squeezed += 1;
        }
    }
    assert!(fitting > 0 && fitting + squeezed + packed == 15, "{fitting} + {squeezed} + {packed}");
    // Nothing was measured with real glyphs, so nothing claims to know the widest line.
    assert!(placed.natural.is_none() && bench.reader.widest().is_none());
    assert_eq!(bench.fonts.loaded_pages(), 0);
    assert!(bench.fonts.page_failed(quran_core::fonts::FontSet::V4Colr, 3));
    // The reading position is the first word, at the top of the view.
    let position = bench.reader.position.unwrap();
    assert_eq!((position.at, position.page, position.top), (WordRef { chapter: 2, verse: 1, word: 1 }, 3, true));
    assert_eq!(bench.reader.location().to_string(), "/2/1-60");
    // No verse or word is reported; only that these made-up lines are not the printed ones.
    assert!(bench.reader.notice.0.iter().all(|line| line.starts_with("Some mushaf lines")), "{:?}", bench.reader.notice);
}

#[test]
fn pages_far_from_the_viewport_hold_nothing_and_the_position_follows() {
    let mut bench = Bench::new(sixty_verses());
    bench.frames(2);
    let total: f32 = bench.reader.blocks.iter().map(|b| b.height).sum();
    // To the last page.
    bench.reader.scroll = total - 900.0;
    bench.frames(3);
    assert_eq!(bench.placed(), [3], "the first pages were released, the last one laid out");
    let position = bench.reader.position.unwrap();
    assert_eq!((position.at.chapter, position.page, position.top), (2, 6, false));
    assert!(position.at.verse > 45, "{:?}", position.at);
    let at = position.at;
    assert_eq!(bench.reader.location().to_string(), format!("/2/1-60#{at}"));

    // The line at the top stays the line at the top when the window's text size changes.
    bench.settings.arabic_font_scale = 7;
    bench.frames(4);
    assert_eq!(bench.reader.position.unwrap().at, at);
    bench.settings.word_by_word.show_translation = false;
    bench.frames(4);
    assert_eq!(bench.reader.position.unwrap().at, at);
}

/// Frames until `done` holds (the fonts load and the sheets draw on workers).
fn frames_until(bench: &mut Bench, done: impl Fn(&Bench) -> bool) -> bool {
    for _ in 0..1000 {
        bench.frame(Vec::new());
        if done(bench) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    false
}

#[test]
fn a_page_font_is_let_go_once_its_sheet_is_drawn_and_had_again_to_draw_anew() {
    // Any V4 page font serves (its glyphs are not these words'): the fixture of the glyph crate, if fetched.
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/qcf-glyphs/tests/fixtures/v4_colr_p1.woff2");
    let Ok(font) = std::fs::read(&fixture) else {
        eprintln!("skipped: no {} (see its fetch.sh)", fixture.display());
        return;
    };
    let cache = std::env::temp_dir().join(format!("quran-eg-let-go-{}", std::process::id()));
    std::fs::create_dir_all(&cache).unwrap();
    let set = quran_core::fonts::FontSet::V4Colr;
    for page in 1..=6 {
        std::fs::write(cache.join(quran_core::fonts::cache_name(&set.path(page))), &font).unwrap();
    }
    let mut bench = Bench::new(sixty_verses());
    bench.fonts = FontStore::new(&bench.ctx, Vec::new(), Some(cache.clone()));
    let drawn_with = |palette| {
        move |b: &Bench| {
            let sheets: Vec<_> = b.reader.blocks.iter().filter_map(|b| b.sheet.as_ref()).collect();
            !sheets.is_empty() && sheets.iter().all(|s| s.spec.fonts[0] && s.spec.palette == palette) && b.reader.blocks.iter().all(|b| b.job.is_none())
        }
    };
    assert!(frames_until(&mut bench, drawn_with(crate::glyphs::Palette::Light)));
    bench.frames(2);
    // Drawn: only page 1's font (every Bismillah) is kept.
    assert_eq!(bench.fonts.loaded_pages(), 1);
    // A new palette: the fonts come back to draw it, and go again.
    bench.colors.glyphs = crate::glyphs::Palette::Dark;
    assert!(frames_until(&mut bench, drawn_with(crate::glyphs::Palette::Dark)));
    bench.frames(2);
    assert_eq!(bench.fonts.loaded_pages(), 1);
    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn opening_at_a_position_puts_its_line_at_the_top() {
    let mut bench = Bench::new(sixty_verses());
    let target = WordRef { chapter: 2, verse: 40, word: 3 };
    bench.reader.pending = Some(target);
    assert_eq!(bench.reader.location().to_string(), "/2/1-60#2:40:3", "known before it is on screen");
    bench.frames(3);
    // Verse 40 has a line to itself here, so its first word starts the top line.
    let position = bench.reader.position.unwrap();
    assert_eq!((position.at, position.top), (WordRef { chapter: 2, verse: 40, word: 1 }, false));
    assert!(bench.placed().contains(&2));

    // A position that is not in the view is dropped: the view stays at its top.
    let mut bench = Bench::new(sixty_verses());
    bench.reader.pending = Some(WordRef { chapter: 3, verse: 1, word: 1 });
    bench.frames(2);
    assert!(bench.reader.pending.is_none() && bench.reader.position.unwrap().top);
}

#[test]
fn a_bismillah_line_is_four_places_for_the_voice_pointer_and_its_surah_head_can_be_gone_to() {
    let mut bench = Bench::new(sixty_verses());
    bench.frames(3);
    let words = &bench.reader.words;
    let first = words.iter().position(|w| w.0 == (2, 1, 1)).unwrap();
    let line: Vec<_> = words[..first].iter().map(|w| w.0).collect();
    assert_eq!(line, [(2, 0, 1), (2, 0, 2), (2, 0, 3), (2, 0, 4)], "just before the surah's first word");
    // Its one placeholder in quarters, right to left, above the first line.
    let b = &words[..first];
    assert!(b.windows(2).all(|p| (p[1].1.right() - p[0].1.left()).abs() < 0.01) && b[0].1.bottom() <= words[first].1.top());
    // From further on, the surah's head comes into view with its first word.
    bench.reader.scroll = 2500.0;
    bench.frames(2);
    bench.reader.go_to_head(2);
    bench.frames(3);
    let line = bench.reader.words.iter().find(|w| w.0 == (2, 0, 1)).expect("the Bismillah line is painted");
    assert!(line.1.top() > 0.0, "{:?} in view", line.1);
    // A word gone to is at the top: the line above it is not in view.
    bench.reader.go_to(Some(WordRef { chapter: 2, verse: 1, word: 1 }));
    bench.frames(3);
    assert!(bench.reader.words.iter().find(|w| w.0 == (2, 0, 1)).is_none_or(|w| w.1.top() < 0.0));
}

/// Each word without a font is a marked box (0.7 em tall, `em` points a glyph em): how many are drawn, and how
/// opaque the faintest is.
fn boxes(out: &egui::FullOutput, em: f32) -> (usize, u8) {
    let word = |r: &egui::epaint::RectShape| (r.rect.height() - em * 0.7).abs() < 0.01;
    let rects = out.shapes.iter().filter_map(|s| if let egui::Shape::Rect(r) = &s.shape { word(r).then_some(r.fill.a()) } else { None });
    rects.fold((0, u8::MAX), |(n, least), a| (n + 1, least.min(a)))
}

/// How many word meanings are drawn.
fn meanings(out: &egui::FullOutput) -> usize {
    out.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "a meaning")).count()
}

/// Whether the frame asked for another.
fn wants_frame(out: &egui::FullOutput) -> bool {
    out.viewport_output.get(&egui::ViewportId::ROOT).is_some_and(|v| v.repaint_delay < std::time::Duration::from_secs(1))
}

/// A page's placement, height and translations' height, and its rows' tops and heights.
type PageLayout = (Option<u64>, f32, f32, Vec<(f32, f32)>);

/// What the layout and the scroll are.
#[derive(Debug, PartialEq)]
struct Layout {
    pages: Vec<PageLayout>,
    scroll: f32,
    /// The loads asked for.
    loads: (u64, bool),
    /// Every word's box on screen.
    words: Vec<((u16, u16, u16), Rect)>,
}

impl Bench {
    fn layout(&self) -> Layout {
        let pages = self.reader.blocks.iter().map(|b| {
            let rows = b.placed.as_ref().map_or_else(Vec::new, |p| p.rows.iter().map(|r| (r.y, r.height)).collect());
            (b.placed.as_ref().map(|p| p.stamp), b.height, b.below, rows)
        });
        let words = self.reader.words.iter().map(|w| (w.0, w.1)).collect();
        Layout { pages: pages.collect(), scroll: self.reader.scroll, loads: (self.reader.generation, self.reader.fetch.is_some()), words }
    }
}

#[test]
fn memorizing_hides_the_ayahs_words_in_their_places_and_lays_out_nothing_again() {
    let mut bench = Bench::new(sixty_verses());
    bench.settings.show_page_translation = true;
    bench.reader.scroll = 700.0;
    // (Its first pages fade in over twice FADE_IN: frames of 1/60 s.)
    bench.frames(24);
    let em = bench.reader.metrics_now(&bench.settings, &bench.colors).em;
    let before = bench.layout();
    let shown = bench.frame(Vec::new());
    let ((all, opaque), notes) = (boxes(&shown, em), meanings(&shown));
    assert!(all > 20 && notes > 20 && !wants_frame(&shown), "{all} boxes, {notes} meanings, settled");

    // Memorizing: the words fade out over a fifth of a second (frames of 1/60 s), and then no frame is asked for.
    bench.settings.hifz = true;
    bench.frames(5);
    let fading = bench.frame(Vec::new());
    let (count, faintest) = boxes(&fading, em);
    assert!(count == all && faintest < opaque && faintest > 0 && wants_frame(&fading), "{count} of {all}, at {faintest} of {opaque}");
    bench.frames(12);
    let hidden = bench.frame(Vec::new());
    assert!(!wants_frame(&hidden), "done fading");
    let (count, _) = boxes(&hidden, em);
    assert!(count < all && meanings(&hidden) == 0, "{count} of {all} boxes, {} meanings", meanings(&hidden));
    // Nothing moved: the same placements, heights (the translations' too) and scroll; nothing loaded again.
    assert_eq!(bench.layout(), before);

    // Each word of an ayah is a box not drawn (its end is drawn, as is the Bismillah line): all shown, all are there.
    let words: Vec<_> = bench.reader.words.iter().map(|w| w.0).filter(|w| w.1 > 0).collect();
    bench.reader.veil.reveal(words.iter().copied());
    assert_eq!(boxes(&bench.frame(Vec::new()), em).0, all);
    assert!(words.len() > 20 && all - count == words.len(), "{all} boxes, {count} memorizing, {} words", words.len());
    bench.reader.veil.reveal([]);
    bench.frames(2);
    // A word clicked shows, fading in; clicked again, it hides.
    let word = *bench.reader.words.iter().find(|w| w.0.1 > 0 && w.0.2 == 2 && w.1.top() > 100.0).expect("a word in view");
    bench.click(word.1.center());
    assert!(bench.reader.veil.revealed().contains(&word.0));
    bench.frames(12);
    assert_eq!(boxes(&bench.frame(Vec::new()), em).0, count + 1);
    bench.click(word.1.center());
    bench.frames(12);
    assert!(bench.reader.veil.revealed().is_empty());
    assert_eq!(boxes(&bench.frame(Vec::new()), em).0, count);
    assert_eq!(bench.layout(), before, "a click lays out nothing either");

    // Memorizing ends: every word and meaning fades back, the words clicked are forgotten, and all is where it was.
    bench.click(word.1.center());
    bench.settings.hifz = false;
    bench.frames(14);
    let back = bench.frame(Vec::new());
    assert!(bench.reader.veil.revealed().is_empty() && !wants_frame(&back));
    assert_eq!((boxes(&back, em), meanings(&back)), ((all, opaque), notes));
    assert_eq!(bench.layout(), before);
}

#[test]
fn the_flashlight_shows_the_words_under_the_mouse_and_the_voice_a_moment() {
    let mut bench = Bench::new(sixty_verses());
    bench.reader.scroll = 700.0;
    // (Its first pages fade in over twice FADE_IN: frames of 1/60 s.)
    bench.frames(24);
    let em = bench.reader.metrics_now(&bench.settings, &bench.colors).em;
    let (_, opaque) = boxes(&bench.frame(Vec::new()), em);
    let before = bench.layout();
    bench.settings.hifz = true;
    bench.frames(20);
    let (count, _) = boxes(&bench.frame(Vec::new()), em);
    let lit = |bench: &mut Bench| boxes(&bench.frame(Vec::new()), em);
    let words = bench.reader.words.clone();
    let line = |w: &super::Slot, k: u16| words.iter().find(|x| x.0 == (w.0.0, w.0.1, k) && (x.1.top() - w.1.top()).abs() < 1.0).copied();
    let word = *words.iter().find(|w| w.0.1 > 0 && w.0.2 == 2 && w.1.top() > 100.0 && line(w, 3).is_some()).expect("a word in view");
    let away = egui::Event::PointerMoved(Pos2::new(3.0, 400.0));

    // Off: the mouse over a word shows nothing (memorizing as ever).
    bench.frame(vec![egui::Event::PointerMoved(word.1.center())]);
    bench.frames(10);
    let out = bench.frame(Vec::new());
    assert!(boxes(&out, em).0 == count && !wants_frame(&out));

    // On: the word fades in over LIGHT_IN (frames of 1/60 s), and is whole and at rest after it.
    bench.settings.hifz_light = true;
    bench.frames(4);
    let (n, faintest) = lit(&mut bench);
    assert!(n == count + 1 && faintest < opaque && faintest > 0, "{n} of {count}, at {faintest}");
    bench.frames(10);
    let out = bench.frame(Vec::new());
    assert!(boxes(&out, em) == (count + 1, opaque) && !wants_frame(&out), "{:?}", boxes(&out, em));
    // The mouse gone: still there a moment, fading, then gone over LIGHT_OUT, and at rest.
    bench.frame(vec![away.clone()]);
    bench.frames(18);
    let (n, faintest) = lit(&mut bench);
    assert!(n == count + 1 && faintest < opaque, "{n} of {count}, at {faintest}");
    bench.frames(20);
    let out = bench.frame(Vec::new());
    assert!(boxes(&out, em).0 == count && !wants_frame(&out));

    // Reaching a word either side: its neighbours on the line show fainter.
    bench.settings.light_reach = 1;
    bench.frame(vec![egui::Event::PointerMoved(word.1.center())]);
    bench.frames(15);
    let (n, faintest) = lit(&mut bench);
    assert!(n == count + 3 && faintest < opaque, "{n} of {count}, at {faintest}");
    // A word clicked stays shown once the light has gone on.
    bench.settings.light_reach = 0;
    bench.click(word.1.center());
    bench.frame(vec![away.clone()]);
    bench.frames(40);
    assert_eq!(lit(&mut bench).0, count + 1);

    // The voice pointer's trail: the words behind the dot it is given, not the one ahead; it moves on, and the light
    // follows it, the words left fading out.
    let other = *words.iter().find(|w| w.0.1 > 0 && w.0.1 != word.0.1 && w.0.2 == 3 && w.1.top() > 100.0 && line(w, 5).is_some()).unwrap();
    let nth = |k: u16| (other.0.0, other.0.1, k);
    let trail = |past: u16, words: &[u16], shade: f32| {
        let w = line(&other, past).unwrap();
        Some(super::Trail { dot: egui::pos2(w.1.left() - 2.0, w.2), shade, words: words.iter().map(|&k| nth(k)).collect() })
    };
    assert!(bench.reader.voice_light(trail(3, &[3], 1.0)) && !bench.reader.voice_light(trail(3, &[3], 0.999)));
    bench.frames(15);
    assert_eq!(lit(&mut bench).0, count + 2, "the word behind the dot alone");
    assert!(bench.reader.voice_light(trail(3, &[3, 2], 1.0)));
    bench.frames(15);
    assert_eq!(lit(&mut bench).0, count + 3);
    assert!(bench.reader.voice_light(trail(4, &[4], 1.0)));
    bench.frames(40);
    assert_eq!(lit(&mut bench).0, count + 2, "word 4 lit, 2 and 3 out");
    assert!(bench.reader.voice_light(None));
    bench.frames(40);
    let out = bench.frame(Vec::new());
    assert!(boxes(&out, em).0 == count + 1 && !wants_frame(&out));
    assert_eq!(bench.layout(), before, "the light lays out nothing");
}

#[test]
fn the_flashlight_reaches_over_an_ayahs_end_to_the_next_ayahs_word() {
    // Page 3 as fifteen lines: 2:1 and 2:2 on the first (2:1's end between them), then an ayah to a line.
    let verses = [verse("2:1", 3, 1), verse("2:2", 3, 1)].into_iter().chain((3..=16).map(|n| verse(&format!("2:{n}"), 3, n as u16 - 1))).collect();
    let mut bench = Bench::new(verses);
    (bench.settings.hifz, bench.settings.hifz_light, bench.settings.light_reach) = (true, true, 1);
    bench.frames(20);
    let words = bench.reader.words.clone();
    let index = |loc| words.iter().position(|w| w.0 == loc).unwrap();
    let (end, next) = (index((2, 1, 1)), index((2, 2, 1)));
    // The ayah's end is drawn between them (a gap) but is no word of the map.
    assert!(next == end + 1 && words[end].1.left() - words[next].1.right() > 1.0, "{:?} {:?}", words[end], words[next]);
    bench.frame(vec![egui::Event::PointerMoved(words[end].1.center())]);
    bench.frames(15);
    let lit = |bench: &Bench, loc| bench.reader.veil.lit(loc);
    assert!(lit(&bench, (2, 1, 1)) == 1.0 && lit(&bench, (2, 2, 1)) == 0.5 && lit(&bench, (2, 2, 2)) == 0.0);
}

#[test]
fn the_flashlight_holds_while_the_page_scrolls_under_a_resting_mouse() {
    let mut bench = Bench::new(sixty_verses());
    bench.reader.scroll = 700.0;
    (bench.settings.hifz, bench.settings.hifz_light) = (true, true);
    bench.frames(20);
    let lit = |bench: &Bench, loc| bench.reader.veil.lit(loc);
    // The mouse resting on a word, the page scrolls a line up under it (as the voice pointer's auto-scroll or the
    // keys scroll it): the word coming under it stays dark.
    let third = *bench.reader.words.iter().find(|w| w.0.1 > 0 && w.0.2 == 3 && w.1.top() > 200.0).expect("a word in view");
    bench.frame(vec![egui::Event::PointerMoved(third.1.center())]);
    bench.frames(40);
    assert_eq!(lit(&bench, third.0), 1.0);
    let next = bench.reader.words.iter().map(|w| w.1.top()).filter(|top| *top > third.1.top() + 1.0).fold(f32::INFINITY, f32::min);
    let pitch = next - third.1.top();
    for _ in 0..10 {
        bench.reader.scroll += pitch / 10.0;
        bench.frame(Vec::new());
    }
    bench.frames(40);
    let p = third.1.center();
    let gap = |w: &&super::Slot| (w.1.left() - p.x).max(p.x - w.1.right()).max(0.0);
    let below = *bench.reader.words.iter().filter(|w| w.1.y_range().contains(p.y)).min_by(|a, b| gap(a).total_cmp(&gap(b))).expect("a line under the mouse");
    assert_ne!(below.0.1, third.0.1);
    assert!(lit(&bench, below.0) == 0.0 && lit(&bench, third.0) == 1.0, "{:?}", below.0);
    // It moves: the word under it.
    bench.frame(vec![egui::Event::PointerMoved(below.1.center())]);
    bench.frames(40);
    assert!(lit(&bench, below.0) == 1.0 && lit(&bench, third.0) == 0.0);
}

#[test]
fn a_sheet_waits_a_while_for_a_font_on_its_way() {
    use super::scroll::font_wait;
    let mut since = None;
    assert_eq!(font_wait(false, &mut since, 1.0), None, "nothing on its way: drawn now");
    assert_eq!(font_wait(true, &mut since, 2.0), Some(super::FONT_WAIT));
    assert_eq!(since, Some(2.0));
    assert!(font_wait(true, &mut since, 2.5).is_some_and(|left| (left - (super::FONT_WAIT - 0.5)).abs() < 1e-9));
    assert_eq!(font_wait(true, &mut since, 2.0 + super::FONT_WAIT), None, "waited long enough: drawn without it");
    // The font came: the next wait starts over.
    assert_eq!(font_wait(false, &mut since, 9.0), None);
    assert_eq!(since, None);
    assert_eq!(font_wait(true, &mut since, 10.0), Some(super::FONT_WAIT));
}

#[test]
fn pages_flying_past_are_not_drawn_until_the_view_slows_down() {
    use super::scroll::{Pace, draw_order, near};
    let (frame, limit) = (1.0 / 60.0, 8000.0);
    let mut pace = Pace::default();
    let mut travel = 0.0;
    // Reading speed (600 points a second, an autoscroll): drawn every frame, drawn ahead below.
    for k in 0..60 {
        travel += 10.0;
        assert!(pace.update(k as f64 * frame, travel, limit));
    }
    assert!(pace.wait(1.0).is_none());
    let lead = pace.lead(800.0);
    assert!((lead - 180.0).abs() < 5.0, "{lead}");
    assert_eq!(near(1000.0, 800.0, lead), (200.0 + lead, 2600.0 + lead), "a view above and two below, moved on");
    // Frames coming unevenly (one at once after another, the steps as even as ever): still reading speed.
    let mut now = 59.0 * frame;
    for k in 0..60 {
        now += if k % 2 == 0 { 0.0005 } else { 2.0 * frame - 0.0005 };
        travel += 10.0;
        assert!(pace.update(now, travel, limit), "frame {k}");
    }
    // A fling (12000 points a second): nothing drawn while it lasts (once measured, a few frames in)...
    for k in 0..30 {
        now += frame;
        travel += 200.0;
        assert!(!pace.update(now, travel, limit) || k < 3, "frame {k}");
    }
    assert_eq!(pace.lead(800.0), 400.0, "at most half a view ahead");
    // ...nor until it has settled a moment, the view at rest; then drawn.
    let stopped = now;
    now += frame;
    assert!(!pace.update(now, travel, limit));
    assert!(pace.wait(now).is_some_and(|w| w > 0.0 && w <= 0.12));
    now = stopped + 0.13;
    assert!(pace.update(now, travel, limit) && pace.wait(now).is_none());
    assert!(pace.lead(800.0).abs() < 50.0, "at rest, no lead");
    // A jump (the scroll bar clicked, a key) counts as flying past.
    now += frame;
    travel -= 5000.0;
    assert!(!pace.update(now, travel, limit));
    // Drawn first: the pages in view, then those the way the view goes, then the others.
    let mut gaps = [300.0, 0.0, -100.0, 900.0, -50.0];
    gaps.sort_by(|a, b| draw_order(*a, 10.0).total_cmp(&draw_order(*b, 10.0)));
    assert_eq!(gaps, [0.0, -50.0, -100.0, 300.0, 900.0]);
    // (Going up, those above count as ahead.)
    gaps.sort_by(|a, b| draw_order(*a, -10.0).total_cmp(&draw_order(*b, -10.0)));
    assert_eq!(gaps, [0.0, -50.0, -100.0, 300.0, 900.0]);
    let mut gaps = [200.0, -300.0];
    gaps.sort_by(|a, b| draw_order(*a, -10.0).total_cmp(&draw_order(*b, -10.0)));
    assert_eq!(gaps, [-300.0, 200.0]);
}

#[test]
fn a_page_on_screen_keeps_its_scale_while_a_wider_line_elsewhere_shrinks_the_rest() {
    use super::scroll::held;
    // Not on screen: the widest line known.
    assert_eq!(held(None, Some(900.0)), Some(Some(900.0)));
    assert_eq!(held(None, None), Some(None));
    // On screen: what it was shown with, while the widest only grows...
    assert_eq!(held(Some(Some(900.0)), Some(950.0)), Some(Some(900.0)));
    assert_eq!(held(Some(None), Some(950.0)), Some(None));
    // ...but not once it is measured anew (the settings changed, the widest forgotten): then the new one.
    assert_eq!(held(Some(Some(900.0)), None), Some(None));
    assert_eq!(held(Some(Some(900.0)), Some(800.0)), Some(Some(800.0)));
}

#[test]
fn pages_in_view_are_shown_together_once_each_is_drawn_and_fade_in() {
    let mut bench = Bench::new(sixty_verses());
    bench.frames(2);
    // The end of the first page and the start of the second in view, each laid out.
    bench.reader.scroll = bench.reader.top_height + bench.reader.blocks[0].height - 300.0;
    bench.frames(2);
    assert!(bench.reader.blocks[..2].iter().all(|b| b.placed.is_some() && b.bare && b.shown.is_some()), "no font can come: shown bare");
    let view = 1200.0;
    for block in &mut bench.reader.blocks {
        (block.shown, block.bare) = (None, false);
    }
    // The first is ready, the second still waits for its sheet: neither is shown.
    bench.reader.blocks[0].bare = true;
    bench.reader.reveal(1.0, view, true, false);
    assert!(bench.reader.blocks.iter().all(|b| b.shown.is_none()));
    // Both ready, but the scale they share still changing: not yet.
    bench.reader.blocks[1].bare = true;
    bench.reader.reveal(1.1, view, false, false);
    assert!(bench.reader.blocks.iter().all(|b| b.shown.is_none()));
    // Nothing in view shown yet: the page below, being drawn, may change the scale too: waited for.
    let spec = super::blocks::Spec {
        px_per_em: 50.0,
        palette: crate::glyphs::Palette::Light,
        set: quran_core::fonts::FontSet::V4Colr,
        fonts: [true; 4],
        content: 0,
        glow: 0,
    };
    bench.reader.blocks[2].job = Some((spec.clone(), Default::default()));
    bench.reader.reveal(1.15, view, true, false);
    assert!(bench.reader.blocks.iter().all(|b| b.shown.is_none()));
    bench.reader.blocks[2].job = None;
    bench.reader.reveal(1.2, view, true, false);
    assert_eq!(bench.reader.blocks.iter().map(|b| b.shown).collect::<Vec<_>>()[..2], [Some(1.2), Some(1.2)]);
    // A page out of view is shown as soon as it is ready, whatever those in view wait for.
    let far = bench.reader.blocks.len() - 1;
    bench.reader.blocks[0].shown = None;
    bench.reader.blocks[0].bare = false;
    let placed = bench.reader.blocks[1].placed.take();
    let block = &mut bench.reader.blocks[far];
    (block.bare, block.placed) = (true, placed);
    // (But not the last page while more verses are coming: they would change its last lines.)
    bench.reader.reveal(1.9, view, true, true);
    assert_eq!((bench.reader.blocks[0].shown, bench.reader.blocks[far].shown), (None, None));
    bench.reader.reveal(2.0, view, true, false);
    assert_eq!((bench.reader.blocks[0].shown, bench.reader.blocks[far].shown), (None, Some(2.0)));

    // A sheet drawn at a size no longer wanted (the scale changed meanwhile) is about to be drawn again: not shown
    // with it; with one of the size wanted, shown.
    let sheet = |px_per_em| super::blocks::LoadedSheet {
        spec: super::blocks::Spec { px_per_em, ..spec.clone() },
        texture: bench.ctx.load_texture("sheet", egui::ColorImage::filled([1, 1], egui::Color32::WHITE), Default::default()),
        vivid: None,
        sprites: Default::default(),
        metrics: None,
        failed_glyphs: Vec::new(),
        version: 1,
    };
    let block = &mut bench.reader.blocks[0];
    (block.bare, block.px_per_em, block.sheet) = (false, 57.0, Some(sheet(58.5)));
    bench.reader.reveal(3.0, view, true, false);
    assert_eq!(bench.reader.blocks[0].shown, None);
    bench.reader.blocks[0].sheet = Some(sheet(57.0));
    bench.reader.reveal(3.1, view, true, false);
    assert_eq!(bench.reader.blocks[0].shown, Some(3.1));

    // Fading in: from nothing to whole over FADE_IN, fast at first.
    assert_eq!((super::fade_in(0.0, false), super::fade_in(super::FADE_IN, false), super::fade_in(9.0, false)), (0.0, 1.0, 1.0));
    assert!(super::fade_in(super::FADE_IN / 2.0, false) > 0.75);
    // The first pages a view shows take twice as long.
    assert!(super::fade_in(super::FADE_IN, true) < 1.0);
    assert_eq!(super::fade_in(2.0 * super::FADE_IN, true), 1.0);
}

#[test]
fn while_scrolling_a_bubble_by_the_scroll_bar_says_the_page() {
    use super::chrome::{Bubble, where_text};
    use quran_core::view::Position;
    let at = Position { at: WordRef { chapter: 2, verse: 150, word: 3 }, page: 23, top: false };
    assert_eq!(where_text(&at).as_deref(), Some("23"));
    // Nothing while the page is not known.
    assert_eq!(where_text(&Position { page: 0, ..at }), None);

    // Fading in as the scrolling starts, whole while it goes on, gone a moment after it stops.
    let (since, moved) = (10.0, 12.0);
    assert_eq!(Bubble::opacity(since, since, since), 0.0);
    assert!(Bubble::opacity(since, since, since + 0.06) > 0.4);
    assert_eq!(Bubble::opacity(since, moved, moved), 1.0);
    assert_eq!(Bubble::opacity(since, moved, moved + 0.6), 1.0, "still there just after");
    assert!((0.0..1.0).contains(&Bubble::opacity(since, moved, moved + 0.8)));
    assert_eq!(Bubble::opacity(since, moved, moved + 1.0), 0.0);
    // Never shown before the reader scrolls.
    assert_eq!(Bubble::opacity(f64::NEG_INFINITY, f64::NEG_INFINITY, 3.0), 0.0);

    // In a view: a slow scroll does not show it; a fast one does, left of the scroll bar; still, it goes.
    let mut bench = Bench::new(sixty_verses());
    bench.frames(3);
    let wheel = |dy: f32| egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, dy), modifiers: Default::default(), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel };
    let bubble = |out: &egui::FullOutput| {
        out.shapes.iter().find_map(|s| match &s.shape {
            // The page number, by the scroll bar (the pages' own number pills are in the column).
            egui::Shape::Text(t) if t.pos.x > 800.0 && !t.galley.text().is_empty() && t.galley.text().chars().all(|c| c.is_ascii_digit()) => Some(t.pos),
            _ => None,
        })
    };
    assert!(bubble(&bench.frame(Vec::new())).is_none());
    bench.frame(vec![egui::Event::PointerMoved(Pos2::new(500.0, 400.0)), wheel(-40.0)]);
    bench.frames(10);
    assert!(bubble(&bench.frame(Vec::new())).is_none(), "not for a slow scroll");
    bench.frame(vec![wheel(-3000.0)]);
    bench.frames(10);
    let at = bubble(&bench.frame(Vec::new())).expect("shown while scrolling fast");
    assert!(at.x < 1000.0 - 10.0 - 20.0 && at.y > 0.0 && at.y < 800.0, "{at:?}");
    bench.frames(90);
    assert!(bubble(&bench.frame(Vec::new())).is_none(), "gone a moment after");
}
