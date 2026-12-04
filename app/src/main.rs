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
        .with_min_inner_size([420.0, 320.0]);
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        "quran-eg",
        options,
        Box::new(|cc| {
            // A wheel notch scrolls 120 points, as in a browser (quran-dx); egui's native default is 40.
            cc.egui_ctx.options_mut(|o| o.input_options.line_scroll_speed = 120.0);
            Ok(Box::new(app::App::new(cc)))
        }),
    )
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
