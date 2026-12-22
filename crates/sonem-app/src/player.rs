use rodio::{source::SeekError, OutputStream, OutputStreamHandle, Sink, Source};
use sonem_core::decode::Reader;
use std::sync::{atomic::{AtomicBool, Ordering::SeqCst}, Arc};
use std::{panic::{catch_unwind, AssertUnwindSafe}, path::Path, time::Duration};

/// A file being played. Decoding runs on the audio thread, where a panic would
/// silence the app for good, so it is contained here.
struct Audio {
    r: Reader,
    block: Vec<f32>,
    at: usize,
    looping: bool,
}

impl Audio {
    fn open(path: &Path, looping: bool) -> Option<Audio> {
        let r = catch_unwind(|| Reader::open(path)).ok()?.ok()?;
        Some(Audio { r, block: vec![], at: 0, looping })
    }

    fn fill(&mut self) -> bool {
        self.block.clear();
        self.at = 0;
        let (r, block) = (&mut self.r, &mut self.block);
        let looping = self.looping;
        let _ = catch_unwind(AssertUnwindSafe(|| {
            if let Some(b) = r.next_block() {
                block.extend_from_slice(b);
            } else if looping && r.seek(0.0) {
                block.extend_from_slice(r.next_block().unwrap_or_default());
            }
        }));
        !self.block.is_empty()
    }
}

impl Iterator for Audio {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if self.at >= self.block.len() && !self.fill() {
            return None;
        }
        self.at += 1;
        let v = self.block[self.at - 1];
        Some(if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 })
    }
}

impl Source for Audio {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        self.r.channels as u16
    }
    fn sample_rate(&self) -> u32 {
        self.r.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        let r = &mut self.r;
        let _ = catch_unwind(AssertUnwindSafe(|| r.seek(pos.as_secs_f64())));
        self.block.clear();
        self.at = 0;
        Ok(())
    }
}

pub struct Player {
    _stream: Option<OutputStream>,
    handle: Option<OutputStreamHandle>,
    sink: Option<Arc<Sink>>,
    seeking: Arc<AtomicBool>,
    pub volume: f32,
    pub looping: bool,
    pub duration: f64,
}

impl Player {
    pub fn new() -> Self {
        let (stream, handle) = match OutputStream::try_default() {
            Ok((s, h)) => (Some(s), Some(h)),
            Err(_) => (None, None),
        };
        Self { _stream: stream, handle, sink: None, seeking: Default::default(), volume: 0.8, looping: false, duration: 0.0 }
    }

    pub fn play(&mut self, path: &Path, from: f64, duration: f64) {
        self.stop();
        self.seeking = Default::default();
        self.duration = duration;
        let Some(audio) = Audio::open(path, self.looping) else { return };
        let sink = self.handle.as_ref().and_then(|h| Sink::try_new(h).ok()).or_else(|| {
            // The output device changed (headphones, driver restart): reopen it.
            let (stream, handle) = OutputStream::try_default().ok()?;
            let sink = Sink::try_new(&handle).ok();
            (self._stream, self.handle) = (Some(stream), Some(handle));
            sink
        });
        let Some(sink) = sink else { return };
        sink.set_volume(self.volume);
        sink.append(audio);
        self.sink = Some(Arc::new(sink));
        if from > 0.0 {
            self.seek(from);
        }
    }

    pub fn stop(&mut self) {
        if let Some(s) = self.sink.take() {
            s.stop();
        }
    }

    pub fn toggle(&mut self) -> bool {
        match &self.sink {
            Some(s) if s.is_paused() => {
                s.play();
                true
            }
            Some(s) if !s.empty() => {
                s.pause();
                false
            }
            _ => false,
        }
    }

    pub fn seek(&mut self, t: f64) {
        let Some(s) = self.sink.clone() else { return };
        // The seek waits for the audio device to answer, which it never does
        // when the device is gone, so the UI must not wait with it. While one
        // is under way further ones (dragging) are skipped.
        if !t.is_finite() || self.seeking.swap(true, SeqCst) {
            return;
        }
        let busy = self.seeking.clone();
        std::thread::spawn(move || {
            let _ = catch_unwind(AssertUnwindSafe(|| s.try_seek(Duration::from_secs_f64(t.max(0.0)))));
            busy.store(false, SeqCst);
        });
    }

    pub fn set_volume(&mut self, v: f32) {
        self.volume = v;
        if let Some(s) = &self.sink {
            s.set_volume(v);
        }
    }

    pub fn playing(&self) -> bool {
        self.sink.as_ref().is_some_and(|s| !s.empty() && !s.is_paused())
    }

    /// Playback position in seconds, wrapped for loops.
    pub fn position(&self) -> Option<f64> {
        let s = self.sink.as_ref()?;
        if s.empty() {
            return None;
        }
        let p = s.get_pos().as_secs_f64();
        Some(if self.duration > 0.0 { p % self.duration } else { p })
    }
}
