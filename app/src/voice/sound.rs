//! The replay's sound: a recording played through the default output with cpal, silent until the replay's listener
//! has joined (`Cue::go`), then from its first sample, the first callback saying when that sample is heard (the
//! output's latency on from now) so that the listener's feed starts with it. The stream is opened on a thread of the
//! sound's own, which holds it until the sound is dropped and meanwhile reads the recording from its file a little
//! ahead of the output (about `AHEAD` s of it in memory, not the whole of it: 5.8 MB a minute at 48 kHz).

use std::collections::VecDeque;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::recorder::WavReader;

/// Seconds of the recording read ahead of the output, and how often they are topped up.
const AHEAD: u32 = 1;
const TOP_UP: Duration = Duration::from_millis(100);

/// How far the sound is: shared by its thread, its callback, the replay's link and the app.
pub struct Cue {
    base: Instant,
    /// The output is open, playing silence.
    ready: AtomicBool,
    /// The recording plays from its start.
    go: AtomicBool,
    /// When its first sample is heard, in ns after `base` plus one (0: not known yet).
    heard: AtomicU64,
    /// The recording's rate and length in samples (0 until it is read), and how many of them have gone out.
    rate: AtomicU32,
    length: AtomicU64,
    played: AtomicU64,
    error: Mutex<Option<String>>,
}

impl Cue {
    fn new() -> Cue {
        Cue {
            base: Instant::now(),
            ready: AtomicBool::new(false),
            go: AtomicBool::new(false),
            heard: AtomicU64::new(0),
            rate: AtomicU32::new(0),
            length: AtomicU64::new(0),
            played: AtomicU64::new(0),
            error: Mutex::new(None),
        }
    }

    pub fn ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }

    /// Plays the recording from its start (the output's next buffer on).
    pub fn go(&self) {
        self.go.store(true, Ordering::Release);
    }

    pub fn playing(&self) -> bool {
        self.go.load(Ordering::Acquire)
    }

    /// When the recording's first sample is heard, once the output has said.
    pub fn heard(&self) -> Option<Instant> {
        let ns = self.heard.load(Ordering::Acquire);
        (ns > 0).then(|| self.base + std::time::Duration::from_nanos(ns - 1))
    }

    fn heard_at(&self, at: Instant) {
        let ns = u64::try_from(at.saturating_duration_since(self.base).as_nanos()).unwrap_or(u64::MAX - 1) + 1;
        let _ = self.heard.compare_exchange(0, ns, Ordering::AcqRel, Ordering::Acquire);
    }

    /// Seconds played and the recording's length, once it is read.
    pub fn progress(&self) -> Option<(f32, f32)> {
        let rate = self.rate.load(Ordering::Relaxed) as f32;
        let length = self.length.load(Ordering::Relaxed) as f32;
        (rate > 0.0).then(|| (self.played.load(Ordering::Relaxed) as f32 / rate, length / rate))
    }

    /// The whole recording has gone to the output.
    pub fn over(&self) -> bool {
        let length = self.length.load(Ordering::Relaxed);
        length > 0 && self.played.load(Ordering::Relaxed) >= length
    }

    pub fn error(&self) -> Option<String> {
        self.error.lock().ok().and_then(|e| e.clone())
    }

    fn fail(&self, e: String) {
        if let Ok(mut slot) = self.error.lock() {
            slot.get_or_insert(e);
        }
    }
}

/// A recording playing (or about to); dropped, it stops.
pub struct Sound {
    pub cue: Arc<Cue>,
    /// Dropped with the sound: its thread lets the stream go.
    _stop: Sender<()>,
}

impl Sound {
    /// Opens `wav` and the output on a thread, silent until the cue's `go`.
    pub fn start(wav: PathBuf) -> Result<Sound, String> {
        let cue = Arc::new(Cue::new());
        let (stop, stopped) = channel::<()>();
        let shared = cue.clone();
        std::thread::Builder::new()
            .name("replay-sound".into())
            .spawn(move || match open(&wav, &shared) {
                Ok((stream, mut reader, ahead)) => {
                    // Nothing is sent: this ends when the sound is dropped.
                    while let Err(RecvTimeoutError::Timeout) = stopped.recv_timeout(TOP_UP) {
                        if let Err(e) = top_up(&mut reader, &ahead) {
                            shared.fail(format!("{}: {e}", wav.display()));
                        }
                    }
                    drop(stream);
                }
                Err(e) => shared.fail(e),
            })
            .map_err(|e| format!("could not start the sound's thread: {e}"))?;
        Ok(Sound { cue, _stop: stop })
    }
}

/// The output playing, the recording being read and what of it has been read.
type Opened = (cpal::Stream, WavReader<File>, Arc<Mutex<Ahead>>);

/// The recording opened and its first `AHEAD` s read, then the default output open and playing silence.
fn open(wav: &Path, cue: &Arc<Cue>) -> Result<Opened, String> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let file = File::open(wav).map_err(|e| format!("{}: {e}", wav.display()))?;
    let mut reader = WavReader::new(file).ok_or_else(|| format!("{}: not a recording this app made", wav.display()))?;
    let rate = reader.rate;
    let ahead = Arc::new(Mutex::new(Ahead { samples: VecDeque::with_capacity((AHEAD * rate) as usize), first: 0, end: false }));
    top_up(&mut reader, &ahead).map_err(|e| format!("{}: {e}", wav.display()))?;
    cue.rate.store(rate, Ordering::Relaxed);
    cue.length.store(reader.len, Ordering::Relaxed);
    let dev = cpal::default_host().default_output_device().ok_or("no sound output found")?;
    let default = dev.default_output_config().map_err(|e| format!("sound output: {e}"))?;
    let channels = default.channels();
    // The recording's own rate where the output takes it, else the output's, the recording stepped through to it.
    let takes = |c: &cpal::SupportedStreamConfigRange| c.channels() == channels && (c.min_sample_rate()..=c.max_sample_rate()).contains(&rate);
    let out_rate = if dev.supported_output_configs().is_ok_and(|mut all| all.any(|c| takes(&c))) { rate } else { default.sample_rate() };
    let config = cpal::StreamConfig { channels, sample_rate: out_rate, buffer_size: cpal::BufferSize::Default };
    let step = f64::from(rate) / f64::from(out_rate);
    let errors = {
        let cue = cue.clone();
        move |e: cpal::Error| cue.fail(format!("sound output: {e}"))
    };
    let (ch, shared, from) = (usize::from(channels), cue.clone(), ahead.clone());
    let stream = match default.sample_format() {
        cpal::SampleFormat::I16 => dev.build_output_stream(config, feed::<i16>(from, step, ch, shared), errors, None),
        _ => dev.build_output_stream(config, feed::<f32>(from, step, ch, shared), errors, None),
    }
    .map_err(|e| format!("sound output: {e}"))?;
    stream.play().map_err(|e| format!("sound output: {e}"))?;
    cue.ready.store(true, Ordering::Release);
    Ok((stream, reader, ahead))
}

/// The recording's samples read and not played yet.
struct Ahead {
    samples: VecDeque<i16>,
    /// The number in the recording of `samples`' first.
    first: u64,
    /// The rest of the recording is in `samples` (or was, and has been played).
    end: bool,
}

impl Ahead {
    /// The recording at `at` (in samples, never less than the last call's), between its two nearest samples; silence
    /// past its end; `None` if it is not read yet. The samples before `at` go.
    fn sample(&mut self, at: f64) -> Option<f32> {
        let i = at as u64;
        let gone = (i.saturating_sub(self.first) as usize).min(self.samples.len());
        self.samples.drain(..gone);
        self.first += gone as u64;
        let f = (at - i as f64) as f32;
        let between = |a: i16, b: i16| (f32::from(a) + (f32::from(b) - f32::from(a)) * f) / 32768.0;
        match (self.samples.front(), self.samples.get(1)) {
            (Some(&a), Some(&b)) => Some(between(a, b)),
            (Some(&a), None) if self.end => Some(between(a, a)),
            (None, _) if self.end => Some(0.0),
            _ => None,
        }
    }
}

/// Reads the recording on until `AHEAD` s of it are waiting for the output.
fn top_up(reader: &mut WavReader<File>, ahead: &Mutex<Ahead>) -> std::io::Result<()> {
    let room = |a: &Ahead| ((AHEAD * reader.rate) as usize).saturating_sub(a.samples.len());
    let want = match ahead.lock() {
        Ok(a) if !a.end => room(&a),
        _ => return Ok(()),
    };
    // Read outside the lock, so the output's callback never waits on the disk.
    let mut block = Vec::with_capacity(want);
    let read = reader.read(want, &mut block);
    if let Ok(mut a) = ahead.lock() {
        a.samples.extend(block);
        // Past the end, or past what could be read: what there is plays out.
        a.end = read.is_err() || reader.left() == 0;
    }
    read.map(drop)
}

/// The data callback: silence until the cue's `go`, then the recording, `step` of its samples a frame, on every channel.
fn feed<T: cpal::SizedSample + cpal::FromSample<f32>>(ahead: Arc<Mutex<Ahead>>, step: f64, channels: usize, cue: Arc<Cue>) -> impl FnMut(&mut [T], &cpal::OutputCallbackInfo) + Send + 'static {
    let mut at = 0.0f64;
    move |out: &mut [T], info: &cpal::OutputCallbackInfo| {
        let Some(mut ahead) = cue.playing().then(|| ahead.lock().ok()).flatten() else {
            out.fill(T::EQUILIBRIUM);
            return;
        };
        if at == 0.0 && !out.is_empty() {
            let t = info.timestamp();
            cue.heard_at(Instant::now() + t.playback.duration_since(t.callback));
        }
        for frame in out.chunks_mut(channels) {
            // Not read yet (the disk was slow): silence, and the recording waits.
            let Some(v) = ahead.sample(at) else {
                frame.fill(T::EQUILIBRIUM);
                continue;
            };
            frame.fill(T::from_sample(v));
            at += step;
        }
        cue.played.store((at as u64).min(cue.length.load(Ordering::Relaxed)), Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_are_read_between_their_neighbours_and_end_in_silence() {
        let mut s = Ahead { samples: VecDeque::from([0, 16384, -16384]), first: 0, end: false };
        assert_eq!((s.sample(0.0), s.sample(0.5), s.sample(1.0)), (Some(0.0), Some(0.25), Some(0.5)));
        assert_eq!(s.sample(2.0), None, "the next sample is not read yet");
        assert_eq!(s.samples, [-16384], "the ones played went");
        s.samples.push_back(16384);
        assert_eq!((s.sample(2.0), s.sample(2.5)), (Some(-0.5), Some(0.0)));
        assert_eq!(s.sample(3.5), None);
        s.end = true;
        assert_eq!((s.sample(3.5), s.sample(4.0), s.sample(9.0)), (Some(0.5), Some(0.0), Some(0.0)));
    }

    #[test]
    fn a_recording_is_topped_up_from_its_file() {
        let path = std::env::temp_dir().join(format!("quran-eg-sound-{}.wav", std::process::id()));
        // A synthetic tone, 2.5 s at 8 kHz.
        let tone: Vec<f32> = (0..20_000).map(|i| (i as f32 * 0.05).sin() * 0.8).collect();
        std::fs::write(&path, crate::recorder::wav_bytes(&tone, 8000)).unwrap();
        let mut reader = WavReader::new(File::open(&path).unwrap()).unwrap();
        let ahead = Mutex::new(Ahead { samples: VecDeque::new(), first: 0, end: false });
        top_up(&mut reader, &ahead).unwrap();
        assert_eq!((ahead.lock().unwrap().samples.len(), reader.len), (8000, 20_000), "a second ahead");
        let mut heard = Vec::new();
        for at in 0..20_000 {
            let v = ahead.lock().unwrap().sample(f64::from(at));
            let v = v.or_else(|| {
                top_up(&mut reader, &ahead).unwrap();
                ahead.lock().unwrap().sample(f64::from(at))
            });
            heard.push(v.unwrap());
            assert!(ahead.lock().unwrap().samples.len() <= 8000);
        }
        let (wav, _) = crate::recorder::read_wav(&crate::recorder::wav_bytes(&tone, 8000)).unwrap();
        assert_eq!(heard, wav.iter().map(|&v| f32::from(v) / 32768.0).collect::<Vec<_>>());
        assert!(ahead.lock().unwrap().end);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn the_cue_says_when_and_how_far() {
        let cue = Cue::new();
        assert_eq!((cue.heard(), cue.progress(), cue.over(), cue.playing()), (None, None, false, false));
        let at = cue.base + std::time::Duration::from_millis(40);
        cue.heard_at(at);
        cue.heard_at(at + std::time::Duration::from_secs(1));
        assert_eq!(cue.heard(), Some(at), "the first sample's time is said once");
        cue.rate.store(16000, Ordering::Relaxed);
        cue.length.store(32000, Ordering::Relaxed);
        cue.played.store(8000, Ordering::Relaxed);
        assert_eq!((cue.progress(), cue.over()), (Some((0.5, 2.0)), false));
        cue.played.store(32000, Ordering::Relaxed);
        assert!(cue.over());
        cue.fail("first".into());
        cue.fail("second".into());
        assert_eq!(cue.error().as_deref(), Some("first"));
    }
}
