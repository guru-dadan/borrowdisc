//! Plays the console's sound on the default output device.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use borrowdisc_core::spu::SAMPLE_RATE;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

/// Samples collected before playing starts, to ride out uneven frames (80 ms).
const CUSHION: usize = SAMPLE_RATE as usize * 2 / 25;
/// The most that waits to be played, so that the sound cannot lag (200 ms).
const LIMIT: usize = SAMPLE_RATE as usize / 5;
/// How far the speed may bend to keep the queue at its cushion: too little to
/// hear, enough to take up the difference between two clocks.
const BEND: f64 = 0.005;

/// Samples on their way to the device, resampled to its rate.
struct Queue {
    frames: VecDeque<[i16; 2]>,
    /// Source samples per device sample.
    step: f64,
    /// Position between the first two queued frames.
    phase: f64,
    playing: bool,
    /// Times the sound stopped for lack of samples.
    dry: u32,
}

impl Queue {
    fn new(device_rate: u32) -> Self {
        Self {
            frames: VecDeque::new(),
            step: f64::from(SAMPLE_RATE) / f64::from(device_rate),
            phase: 0.0,
            playing: false,
            dry: 0,
        }
    }

    /// Takes interleaved stereo samples.
    fn push(&mut self, samples: &[i16]) {
        self.frames.extend(samples.as_chunks::<2>().0);
        let excess = self.frames.len().saturating_sub(LIMIT);
        self.frames.drain(..excess);
    }

    /// Whether so little waits that the console should hurry.
    fn low(&self) -> bool {
        self.frames.len() < CUSHION / 2
    }

    /// The next device frame: silence until there is enough to play.
    fn next(&mut self) -> [f32; 2] {
        self.playing |= self.frames.len() >= CUSHION;
        if !self.playing || self.frames.len() < 2 {
            self.dry += u32::from(self.playing);
            self.playing = false;
            return [0.0; 2];
        }
        let (from, to) = (self.frames[0], self.frames[1]);
        let at = self.phase as f32;
        // A queue that fills up is played a little faster, one that runs dry
        // a little slower.
        let off = (self.frames.len() as f64 / CUSHION as f64 - 1.0).clamp(-1.0, 1.0);
        let frame = std::array::from_fn(|side| {
            let from = f32::from(from[side]);
            (from + (f32::from(to[side]) - from) * at) / 32768.0
        });
        self.phase += self.step * (1.0 + BEND * off);
        while self.phase >= 1.0 {
            self.phase -= 1.0;
            self.frames.pop_front();
        }
        frame
    }
}

/// An open output stream. Dropping it stops the sound.
pub struct Audio {
    queue: Arc<Mutex<Queue>>,
    _stream: cpal::Stream,
}

impl Audio {
    pub fn open() -> Result<Self, String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("there is no output device")?;
        let supported = device.default_output_config().map_err(|e| e.to_string())?;
        let format = supported.sample_format();
        let config = supported.config();
        let queue = Arc::new(Mutex::new(Queue::new(config.sample_rate)));
        let stream = match format {
            SampleFormat::F32 => build::<f32>(&device, config, queue.clone()),
            SampleFormat::I16 => build::<i16>(&device, config, queue.clone()),
            SampleFormat::U16 => build::<u16>(&device, config, queue.clone()),
            SampleFormat::I32 => build::<i32>(&device, config, queue.clone()),
            other => return Err(format!("unsupported sample format {other}")),
        }?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Self {
            queue,
            _stream: stream,
        })
    }

    /// Times the sound ran dry since the last call.
    pub fn take_dry(&self) -> u32 {
        self.queue
            .lock()
            .map_or(0, |mut queue| std::mem::take(&mut queue.dry))
    }

    /// Whether so little waits that the console should hurry.
    pub fn low(&self) -> bool {
        self.queue.lock().is_ok_and(|queue| queue.low())
    }

    pub fn push(&self, samples: &[i16]) {
        if let Ok(mut queue) = self.queue.lock() {
            queue.push(samples);
        }
    }
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    queue: Arc<Mutex<Queue>>,
) -> Result<cpal::Stream, String> {
    let channels = usize::from(config.channels);
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                let Ok(mut queue) = queue.lock() else {
                    return;
                };
                for out in data.chunks_mut(channels) {
                    let [left, right] = queue.next();
                    if let [mono] = out {
                        *mono = T::from_sample((left + right) / 2.0);
                        continue;
                    }
                    for (n, sample) in out.iter_mut().enumerate() {
                        *sample = T::from_sample([left, right].get(n).copied().unwrap_or(0.0));
                    }
                }
            },
            |error| eprintln!("sound: {error}"),
            None,
        )
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playing_waits_for_a_cushion() {
        let mut queue = Queue::new(SAMPLE_RATE);
        queue.push(&[16384; 2]);
        assert_eq!(queue.next(), [0.0; 2]);
        queue.push(&vec![16384; 2 * CUSHION]);
        assert_eq!(queue.next(), [0.5; 2]);
        assert!(!queue.low());
        for _ in 0..2 * CUSHION {
            queue.next();
        }
        assert_eq!(queue.dry, 1);
        assert!(queue.low());
    }

    #[test]
    fn a_faster_device_reads_between_samples() {
        let mut queue = Queue::new(2 * SAMPLE_RATE);
        let ramp: Vec<i16> = (0..CUSHION as i16).flat_map(|n| [n, -n]).collect();
        queue.push(&ramp);
        let half = 0.5 / 32768.0;
        assert_eq!(queue.next(), [0.0; 2]);
        assert_eq!(queue.next(), [half, -half]);
    }

    #[test]
    fn a_filling_queue_is_played_faster() {
        let consumed = |frames: usize| {
            let mut queue = Queue::new(SAMPLE_RATE);
            queue.push(&vec![0; 2 * frames]);
            for _ in 0..1000 {
                queue.next();
            }
            frames - queue.frames.len()
        };
        assert!(consumed(2 * CUSHION) > 1000);
        assert!(consumed(CUSHION) <= 1000);
    }

    #[test]
    fn old_samples_are_dropped_rather_than_lagging() {
        let mut queue = Queue::new(SAMPLE_RATE);
        queue.push(&vec![0; 4 * LIMIT]);
        assert_eq!(queue.frames.len(), LIMIT);
    }
}
