//! The Noble Quran: a native reader for the 15-line Madani mushaf.
//!
//! - `app`: state, navigation, persistence of settings and location.
//! - `header`, `lists`, `settings_panel`: the chrome and the two lists.
//! - `reader`: the mushaf views (loading, layout, scrolling, drawing).
//! - `fonts`: fetching, caching and freeing font files.
//! - `sheet`: a page's words rasterised into one texture.
//! - `glyphs` / `arabic`: QCF page glyphs / shaped fallback text.
//! - `theme`, `kit`: colours and small widgets.
//! - `task`, `net`: work and requests off the frame (threads natively, a queue and `fetch` in a browser).
//! - `web` (web build only): the address bar, history and tab title.
//! - `recorder`, `voice` (desktop only): recording the recitation, and the voice pointer that follows it.
//! - `offline` (desktop only): the copy of the API's answers kept for reading offline.
//! - `dev` (desktop only): hooks for measuring the app from outside.

mod app;
mod arabic;
#[cfg(not(target_arch = "wasm32"))]
mod dev;
mod fonts;
mod glyphs;
mod header;
mod juz_start;
mod kit;
mod lists;
mod net;
#[cfg(not(target_arch = "wasm32"))]
mod offline;
mod pointer;
mod reader;
#[cfg(not(target_arch = "wasm32"))]
mod recorder;
mod remote;
mod search;
mod settings_panel;
mod sheet;
mod stats;
mod task;
mod theme;
#[cfg(not(target_arch = "wasm32"))]
mod turn;
#[cfg(not(target_arch = "wasm32"))]
mod voice;

#[cfg(target_arch = "wasm32")]
mod web;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    // Page sheets (MBs each, made on worker threads) go back to the OS when freed:
    // glibc's adaptive threshold would otherwise keep ~40 MB of them in its arenas.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 1 << 20);
    }
    let viewport = egui::ViewportBuilder::default()
        .with_title("The Noble Quran")
        .with_app_id("quran-eg")
        .with_inner_size([1100.0, 860.0])
        .with_min_inner_size([420.0, 320.0])
        .with_icon(icon());
    // (The system's fonts come in through `SystemFonts`, made when first needed.)
    let options = eframe::NativeOptions { viewport, system_font_fallback: false, ..Default::default() };
    eframe::run_native(
        "quran-eg",
        options,
        Box::new(|cc| {
            cc.egui_ctx.add_font_provider(std::sync::Arc::new(SystemFonts::default()));
            // A wheel notch scrolls 120 points, as in a browser (quran-dx); egui's native default is 40.
            cc.egui_ctx.options_mut(|o| o.input_options.line_scroll_speed = 120.0);
            Ok(Box::new(app::App::new(cc)))
        }),
    )
}

/// The window's icon: the app's own, at 64 px. (Without one, eframe decodes and keeps its own 512 px icon, 1 MB.)
#[cfg(not(target_arch = "wasm32"))]
fn icon() -> egui::IconData {
    let Ok(big) = eframe::icon_data::from_png_bytes(include_bytes!("../../packaging/quran-eg.png")) else {
        return egui::IconData::default();
    };
    shrink(&big, 4)
}

/// `icon` scaled down `by` times: each pixel the mean of its square, weighted by alpha (the colours are unmultiplied).
#[cfg(not(target_arch = "wasm32"))]
fn shrink(icon: &egui::IconData, by: u32) -> egui::IconData {
    let (width, height) = (icon.width / by, icon.height / by);
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let mut sum = [0u32; 4];
            for (sx, sy) in (0..by * by).map(|i| (x * by + i % by, y * by + i / by)) {
                let p = &icon.rgba[((sy * icon.width + sx) * 4) as usize..][..4];
                let a = u32::from(p[3]);
                for c in 0..3 {
                    sum[c] += u32::from(p[c]) * a;
                }
                sum[3] += a;
            }
            let colour = |c: usize| sum[c].checked_div(sum[3]).unwrap_or(0) as u8;
            rgba.extend_from_slice(&[colour(0), colour(1), colour(2), (sum[3] / (by * by)) as u8]);
        }
    }
    egui::IconData { rgba, width, height }
}

/// The system's fonts, for letters the built-in ones lack: eframe's provider, made on the first such letter. It lists
/// every installed font when made (2 MB, and 5 MB of font files mapped), which most sessions, all of whose text the
/// built-in fonts draw, never need. The first such letter waits for the listing (once, a fraction of a second).
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct SystemFonts(std::sync::OnceLock<egui_system_font_provider::SystemFontProvider>);

#[cfg(not(target_arch = "wasm32"))]
impl egui::epaint::text::FontProvider for SystemFonts {
    fn font_for(&self, request: &egui::epaint::text::FallbackRequest<'_>) -> Option<egui::epaint::text::FontInsert> {
        self.0.get_or_init(egui_system_font_provider::SystemFontProvider::new).font_for(request)
    }
}

/// The web build: the app runs in the page's canvas (see `web/index.html`).
#[cfg(target_arch = "wasm32")]
fn main() {
    use wasm_bindgen::JsCast as _;

    wasm_bindgen_futures::spawn_local(async {
        let document = web_sys::window().and_then(|w| w.document()).expect("a document");
        let canvas = document
            .get_element_by_id("app")
            .and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok())
            .expect("the page has a canvas with id `app`");
        let started = eframe::WebRunner::new()
            .start(canvas, eframe::WebOptions::default(), Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
            .await;
        // The page shows "Loading…" until the app draws; if it can't start, it says why.
        if let Some(loading) = document.get_element_by_id("loading") {
            match started {
                Ok(()) => loading.remove(),
                Err(e) => loading.set_text_content(Some(&format!("The app could not start: {e:?}"))),
            }
        }
    });
}
