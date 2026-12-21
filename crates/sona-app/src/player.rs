use rodio::{Decoder, OutputStream, OutputStreamHandle, Sink, Source};
use std::{fs::File, io::BufReader, path::Path, time::Duration};

pub struct Player {
    _stream: Option<OutputStream>,
    handle: Option<OutputStreamHandle>,
    sink: Option<Sink>,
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
        Self { _stream: stream, handle, sink: None, volume: 0.8, looping: false, duration: 0.0 }
    }

    pub fn play(&mut self, path: &Path, from: f64, duration: f64) {
        self.stop();
        self.duration = duration;
        let Some(h) = &self.handle else { return };
        let Ok(file) = File::open(path) else { return };
        let Ok(dec) = Decoder::new(BufReader::new(file)) else { return };
        let Ok(sink) = Sink::try_new(h) else { return };
        sink.set_volume(self.volume);
        if self.looping {
            sink.append(dec.buffered().repeat_infinite());
        } else {
            sink.append(dec);
        }
        if from > 0.0 {
            let _ = sink.try_seek(Duration::from_secs_f64(from));
        }
        self.sink = Some(sink);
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
        if let Some(s) = &self.sink {
            let _ = s.try_seek(Duration::from_secs_f64(t.max(0.0)));
        }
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
