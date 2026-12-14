use super::{Mixer, Output, Play};
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    FromSample, SampleFormat, SizedSample, Stream, StreamConfig,
};
use crossbeam_queue::ArrayQueue;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

#[derive(Clone)]
struct Sender {
    queue: Arc<ArrayQueue<Play>>,
    lost: Arc<AtomicBool>,
}
impl Sender {
    fn new() -> Self {
        Self {
            queue: Arc::new(ArrayQueue::new(32)),
            lost: Arc::new(AtomicBool::new(false)),
        }
    }
    fn disconnect(&self) {
        self.lost.store(true, Ordering::Relaxed);
    }
}
/// Open from the window thread. Missing, unsupported or lost devices go
/// silent. Opening a new Device starts with an empty queue.
pub struct Device {
    sender: Sender,
    _stream: Option<Stream>,
}
impl Device {
    pub fn open() -> Self {
        let sender = Sender::new();
        let stream = connect(&sender);
        if stream.is_none() {
            sender.disconnect();
        }
        Self {
            sender,
            _stream: stream,
        }
    }
}
impl Output for Device {
    fn play(&mut self, sound: Play) -> bool {
        !self.sender.lost.load(Ordering::Relaxed) && self.sender.queue.push(sound).is_ok()
    }
}
fn connect(sender: &Sender) -> Option<Stream> {
    let device = cpal::default_host().default_output_device()?;
    let format = device.default_output_config().ok()?;
    let config = format.config();
    let stream = match format.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, &config, sender),
        SampleFormat::I16 => build::<i16>(&device, &config, sender),
        SampleFormat::U16 => build::<u16>(&device, &config, sender),
        _ => None,
    }?;
    stream.play().ok()?;
    Some(stream)
}
fn build<T: SizedSample + FromSample<f32>>(
    d: &cpal::Device,
    config: &StreamConfig,
    sender: &Sender,
) -> Option<Stream> {
    let queue = sender.queue.clone();
    let errors = sender.clone();
    let channels = config.channels as usize;
    let mut mixer = Mixer::new(config.sample_rate.0);
    d.build_output_stream(
        config,
        move |samples: &mut [T], _| {
            for _ in 0..queue.capacity() {
                let Some(sound) = queue.pop() else { break };
                mixer.play(sound);
            }
            for frame in samples.chunks_exact_mut(channels) {
                let [l, r] = mixer.next_frame();
                if channels == 1 {
                    frame[0] = T::from_sample((l + r) * 0.5);
                } else {
                    frame[0] = T::from_sample(l);
                    frame[1] = T::from_sample(r);
                    frame[2..].fill(T::from_sample(0.));
                }
            }
        },
        move |_| errors.disconnect(),
        None,
    )
    .ok()
}
#[test]
fn lost_device_drops_requests() {
    let mut device = Device {
        sender: Sender::new(),
        _stream: None,
    };
    let play = Play {
        tone: super::Tone::PICKUP,
        gains: [0.5; 2],
    };
    assert!(device.play(play));
    device.sender.disconnect();
    assert!(!device.play(play));
}
