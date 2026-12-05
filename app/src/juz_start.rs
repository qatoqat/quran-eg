//! The first verse of each juz, for the juz tiles: fetched once, shaped once into one texture.

use std::collections::HashMap;
use std::sync::mpsc::Receiver;

use egui::{Color32, ColorImage, Mesh, Rect, Shape, TextureHandle, TextureOptions, Ui, epaint::Vertex, pos2, vec2};
use quran_core::api::VerseQuery;
use quran_core::lists::juz_start;
use quran_core::settings;

use crate::glyphs::Palette;
use crate::reader::Env;
use crate::remote::RETRY_AFTER;
use crate::sheet::{self, Request, Sprite, Text};
use crate::task::{self, Poll};

/// Size of the verse text for an Arabic text setting, in points: half the reader's.
pub fn size(arabic_font_scale: u8) -> f32 {
    settings::mushaf_em(arabic_font_scale) / 2.0
}
/// Words kept of each verse: more than any tile shows.
const WORDS: usize = 9;
/// The fade at the end of a line that does not fit, as a share of the tile's width.
const FADE: f32 = 0.15;

type Drawn = (f32, ColorImage, HashMap<u64, Sprite>);

#[derive(Default)]
pub struct JuzStarts {
    asked: bool,
    pending: Vec<(u8, Receiver<Option<String>>)>,
    texts: HashMap<u8, String>,
    failed_at: Option<f64>,
    /// How many verses, and at what size, the texture was drawn for.
    drawn_for: (usize, f32),
    job: Option<Receiver<Drawn>>,
    sheet: Option<(TextureHandle, HashMap<u64, Sprite>, f32)>,
}

impl JuzStarts {
    /// Free the texture (the list is not on screen).
    pub fn release(&mut self) {
        self.sheet = None;
        self.job = None;
        self.drawn_for = (0, 0.0);
    }

    /// Ask for the verses (once; again after a failure), and draw them when they are all there.
    pub fn ensure(&mut self, ui: &Ui, env: &mut Env<'_>) {
        if env.juzs.is_empty() {
            return;
        }
        let now = ui.input(|i| i.time);
        if self.failed_at.is_some_and(|at| now - at >= RETRY_AFTER) {
            self.asked = false;
        }
        if !self.asked {
            self.asked = true;
            self.failed_at = None;
            let query = VerseQuery { words: false, translations: Vec::new(), word_fields: Vec::new(), translation_fields: Vec::new(), ..VerseQuery::default() };
            for juz in env.juzs.iter().filter(|j| !self.texts.contains_key(&j.juz_number)) {
                let Some((chapter, verse)) = juz_start(juz) else { continue };
                let call = env.client.verse_by_key_call(&format!("{chapter}:{verse}"), &query);
                let rx = crate::net::call(ui.ctx(), call, |answer| answer.ok().and_then(|v| v.text_uthmani));
                self.pending.push((juz.juz_number, rx));
            }
        }
        let mut failed = false;
        self.pending.retain(|(n, rx)| match task::poll(rx) {
            Poll::Pending => true,
            Poll::Done(Some(text)) => {
                self.texts.insert(*n, text.split_whitespace().take(WORDS).collect::<Vec<_>>().join(" "));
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
        self.draw(ui, env);
    }

    fn draw(&mut self, ui: &Ui, env: &mut Env<'_>) {
        let ppp = ui.ctx().pixels_per_point();
        let size = size(env.settings.arabic_font_scale);
        if let Some(Poll::Done((drawn_for, image, sprites))) = self.job.as_ref().map(task::poll) {
            self.job = None;
            self.sheet = Some((ui.ctx().load_texture("juz-starts", image, TextureOptions::LINEAR), sprites, drawn_for));
        }
        let current = self.sheet.as_ref().is_some_and(|s| s.2 == ppp) && self.drawn_for == (self.texts.len(), size);
        if current || self.job.is_some() || !self.pending.is_empty() || self.texts.is_empty() {
            return;
        }
        let Some(fallback) = env.fonts.fallback() else { return };
        self.drawn_for = (self.texts.len(), size);
        let requests = self.texts.iter().map(|(n, t)| Request { key: u64::from(*n), glyph: None, text: Some(Text::plain(t.clone(), 1.0)) }).collect();
        self.job = Some(task::run(task::Pool::Draw, ui.ctx(), move || {
            let job = sheet::Job { requests, fonts: Vec::new(), fallback: Some(fallback), ornaments: None, px_per_em: size * ppp, palette: Palette::Light };
            let sheet = sheet::build(job);
            (ppp, ColorImage::from_rgba_premultiplied([sheet.width, sheet.height], &sheet.rgba), sheet.sprites)
        }));
    }

    /// The verse of juz `n` at `size` points, starting at the right of `room`, fading out at the left end when it is wider.
    pub fn paint(&self, ui: &Ui, n: u8, room: Rect, size: f32, color: Color32) {
        let Some((texture, sprites, _)) = &self.sheet else { return };
        let Some(sprite) = sprites.get(&u64::from(n)) else { return };
        let fade = (room.width() * FADE).max(1.0);
        let over = sprite.advance * size > room.width();
        let baseline = room.center().y + size * 0.3;
        let mut mesh = Mesh::with_texture(texture.id());
        let mut pen = room.right();
        for part in &sprite.parts {
            pen -= part.advance * size;
            let image = Rect::from_min_size(pos2(pen + part.left * size, baseline - part.top * size), vec2(part.size[0], part.size[1]) * size);
            if image.right() < room.left() {
                continue;
            }
            let tint = |x: f32| if over { color.gamma_multiply(((x - room.left()) / fade).clamp(0.0, 1.0)) } else { color };
            let (u, v) = ([part.uv[0], part.uv[2]], [part.uv[1], part.uv[3]]);
            let at = mesh.vertices.len() as u32;
            for (x, y, i, j) in [(image.left(), image.top(), 0, 0), (image.right(), image.top(), 1, 0), (image.right(), image.bottom(), 1, 1), (image.left(), image.bottom(), 0, 1)] {
                mesh.vertices.push(Vertex { pos: pos2(x, y), uv: pos2(u[i], v[j]), color: tint(x) });
            }
            mesh.indices.extend([at, at + 1, at + 2, at, at + 2, at + 3]);
        }
        ui.painter().with_clip_rect(room).add(Shape::mesh(mesh));
    }
}
