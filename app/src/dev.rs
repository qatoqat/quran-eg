//! Hooks for measuring the app from outside (desktop only), inert unless their variable is set:
//! - `QURAN_EG_AUTOSCROLL=<points/s>`: once the view has loaded, it scrolls to its end and back to the top, once.
//! - `QURAN_EG_EXIT_AFTER=<s>`: the app closes this long after the scroll's trip (or its start, without one),
//!   printing what its textures hold.
//! - `QURAN_EG_MAXIMIZED=1`: the window starts maximized.
//! - with `QURAN_EG_STATS`: what the textures hold, once a second while there are frames.

use std::sync::{LazyLock, Mutex};

fn var(name: &str) -> Option<f64> {
    std::env::var(name).ok()?.parse().ok()
}

static SPEED: LazyLock<Option<f64>> = LazyLock::new(|| var("QURAN_EG_AUTOSCROLL"));
static EXIT: LazyLock<Option<f64>> = LazyLock::new(|| var("QURAN_EG_EXIT_AFTER"));

#[derive(Default)]
struct Trip {
    up: bool,
    /// When the scroll first stood at the end (more verses may still be coming).
    at_end: Option<f64>,
    done: Option<f64>,
}

static TRIP: Mutex<Trip> = Mutex::new(Trip { up: false, at_end: None, done: None });

/// The view's scroll offset, moved on by the autoscroll.
pub fn autoscroll(ctx: &egui::Context, scroll: f32, max: f32) -> f32 {
    let (Some(speed), Ok(mut trip)) = (*SPEED, TRIP.lock()) else { return scroll };
    if trip.done.is_some() || max <= 0.0 {
        return scroll;
    }
    let (now, dt) = ctx.input(|i| (i.time, f64::from(i.stable_dt).min(0.1)));
    let step = (speed * dt) as f32;
    ctx.request_repaint();
    if trip.up {
        let next = (scroll - step).max(0.0);
        if next == 0.0 {
            trip.done = Some(now);
            eprintln!("dev: autoscroll back at the top after {now:.1} s");
        }
        return next;
    }
    if scroll >= max - 1.0 {
        let since = *trip.at_end.get_or_insert(now);
        if now - since > 2.0 {
            trip.up = true;
            eprintln!("dev: autoscroll at the end ({max:.0} pt) after {now:.1} s");
        }
        return max;
    }
    trip.at_end = None;
    (scroll + step).min(max)
}

fn textures(ctx: &egui::Context) {
    let tex = ctx.tex_manager();
    let tex = tex.read();
    let bytes: usize = tex.allocated().map(|(_, m)| m.bytes_used()).sum();
    eprintln!("dev: textures {} ({:.1} MB)", tex.num_allocated(), bytes as f64 / 1_048_576.0);
}

/// The textures' report, and closing the app when its time is up.
pub fn tick(ctx: &egui::Context) {
    static SHOWN: Mutex<f64> = Mutex::new(f64::NEG_INFINITY);
    static MAXIMIZED: std::sync::Once = std::sync::Once::new();
    if std::env::var_os("QURAN_EG_MAXIMIZED").is_some_and(|v| v == "1") {
        MAXIMIZED.call_once(|| ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true)));
    }
    let now = ctx.input(|i| i.time);
    if crate::stats::on()
        && let Ok(mut shown) = SHOWN.lock()
        && now - *shown >= 1.0
    {
        *shown = now;
        textures(ctx);
    }
    let Some(after) = *EXIT else { return };
    let from = if SPEED.is_some() { TRIP.lock().ok().and_then(|t| t.done) } else { Some(0.0) };
    let Some(from) = from else { return };
    let left = from + after - now;
    if left > 0.0 {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
        return;
    }
    textures(ctx);
    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
}
