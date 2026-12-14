use super::{Mixer, Output, Play, Priority, DETAIL_LIMIT};
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    FromSample, SampleFormat, SizedSample, Stream, StreamConfig,
};
use crossbeam_queue::ArrayQueue;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const CHECK_INTERVAL: Duration = Duration::from_secs(1);
const MAX_AGE: Duration = Duration::from_millis(100);
const QUEUE_CAPACITY: usize = 32;

#[derive(Clone)]
struct Sender {
    queue: Arc<ArrayQueue<(Instant, Play)>>,
    details: Arc<ArrayQueue<(Instant, Play)>>,
    lost: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
}
impl Sender {
    fn new() -> Self {
        Self {
            queue: Arc::new(ArrayQueue::new(QUEUE_CAPACITY)),
            details: Arc::new(ArrayQueue::new(DETAIL_LIMIT)),
            lost: Arc::new(AtomicBool::new(false)),
            running: Arc::new(AtomicBool::new(true)),
        }
    }
    fn disconnect(&self) {
        self.lost.store(true, Ordering::Relaxed);
    }
    fn healthy(&self) -> bool {
        !self.lost.load(Ordering::Relaxed) && self.running.swap(false, Ordering::Relaxed)
    }
    fn drain(&self, mixer: &mut Mixer) {
        self.running.store(true, Ordering::Relaxed);
        for queue in [&self.queue, &self.details] {
            for _ in 0..queue.capacity() {
                let Some((created, sound)) = queue.pop() else {
                    break;
                };
                if !self.lost.load(Ordering::Relaxed) && created.elapsed() <= MAX_AGE {
                    mixer.play(sound);
                }
            }
        }
    }
}

#[derive(Default, Clone)]
struct Route(Arc<Mutex<Option<Sender>>>);
impl Output for Route {
    fn play(&mut self, sound: Play) -> bool {
        let Ok(route) = self.0.try_lock() else {
            return false;
        };
        route.as_ref().is_some_and(|sender| {
            let queue = match sound.priority {
                Priority::Normal => &sender.queue,
                Priority::Detail => &sender.details,
            };
            !sender.lost.load(Ordering::Relaxed) && queue.push((Instant::now(), sound)).is_ok()
        })
    }
}

// Only the worker owns streams. Every successful connection gets a fresh
// queue. Neither closing the old stream nor opening the new one holds a lock.
struct Monitor<D, S> {
    route: Route,
    active: Option<(D, S, Sender)>,
}
impl<D, S> Monitor<D, S> {
    fn refresh(
        &mut self,
        default: Option<D>,
        same: impl FnOnce(&D, &D) -> bool,
        connect: impl FnOnce(&D, &Sender) -> Option<S>,
    ) {
        if let (Some((device, _, sender)), Some(current)) = (&self.active, &default) {
            if same(device, current) && sender.healthy() {
                return;
            }
        }
        if let Some(sender) = self.route.0.lock().unwrap().take() {
            sender.disconnect();
        }
        self.active = None;
        if let Some(device) = default {
            let sender = Sender::new();
            if let Some(stream) = connect(&device, &sender) {
                *self.route.0.lock().unwrap() = Some(sender.clone());
                self.active = Some((device, stream, sender));
            }
        }
    }
}

/// Keep following the default output on a worker, including after a silent
/// startup, a callback error, a stalled stream or a change of headphones.
pub struct Device {
    route: Route,
    stop: mpsc::Sender<()>,
    worker: Option<JoinHandle<()>>,
}
impl Device {
    pub fn open() -> Self {
        let route = Route::default();
        let worker_route = route.clone();
        let (stop, shutdown) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("audio output".into())
            .spawn(move || {
                let mut monitor = Monitor {
                    route: worker_route,
                    active: None,
                };
                loop {
                    monitor.refresh(
                        cpal::default_host().default_output_device(),
                        same_device,
                        connect,
                    );
                    if !matches!(
                        shutdown.recv_timeout(CHECK_INTERVAL),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                }
            })
            .ok();
        Self {
            route,
            stop,
            worker,
        }
    }
}
impl Drop for Device {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
impl Output for Device {
    fn play(&mut self, sound: Play) -> bool {
        self.route.play(sound)
    }
}

#[cfg(target_os = "macos")]
fn same_device(left: &cpal::Device, right: &cpal::Device) -> bool {
    use cpal::platform::DeviceInner::CoreAudio;
    let (CoreAudio(left), CoreAudio(right)) = (left.as_inner(), right.as_inner());
    left == right
}
#[cfg(target_os = "windows")]
fn same_device(left: &cpal::Device, right: &cpal::Device) -> bool {
    use cpal::platform::DeviceInner::Wasapi;
    matches!((left.as_inner(),right.as_inner()),(Wasapi(left),Wasapi(right)) if left==right)
}
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn same_device(left: &cpal::Device, right: &cpal::Device) -> bool {
    left.name().ok() == right.name().ok()
}

fn connect(device: &cpal::Device, sender: &Sender) -> Option<Stream> {
    let format = device.default_output_config().ok()?;
    let config = format.config();
    let stream = match format.sample_format() {
        SampleFormat::F32 => build::<f32>(device, &config, sender),
        SampleFormat::I16 => build::<i16>(device, &config, sender),
        SampleFormat::U16 => build::<u16>(device, &config, sender),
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
    let input = sender.clone();
    let errors = sender.clone();
    let channels = config.channels as usize;
    let mut mixer = Mixer::new(config.sample_rate.0);
    d.build_output_stream(
        config,
        move |samples: &mut [T], _| {
            input.drain(&mut mixer);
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
    let mut route = Route::default();
    let mut monitor = Monitor {
        route: route.clone(),
        active: None,
    };
    let play = Play {
        tone: super::Tone::PICKUP,
        priority: Priority::Normal,
        gains: [0.5; 2],
    };
    let open = |_: &u8, sender: &Sender| Some(sender.clone());
    monitor.refresh(None, u8::eq, open);
    assert!(!route.play(play));
    monitor.refresh(Some(1), u8::eq, open);
    let original = monitor.active.as_ref().unwrap().1.clone();
    assert!(route.play(play));
    original.disconnect();
    assert!(!route.play(play));
    monitor.refresh(Some(1), u8::eq, |_, _| None);
    assert!(!route.play(play));
    monitor.refresh(Some(1), u8::eq, open);
    let replacement = monitor.active.as_ref().unwrap().1.clone();
    assert!(replacement.queue.is_empty());
    assert!(route.play(play));
    monitor.refresh(Some(1), u8::eq, |_, _| panic!("healthy stream reopened"));
    // A different default replaces even a working stream.
    monitor.refresh(Some(2), u8::eq, open);
    assert!(replacement.lost.load(Ordering::Relaxed));
    let current = &monitor.active.as_ref().unwrap().1;
    assert!(current.queue.is_empty());
    current
        .queue
        .push((Instant::now() - 2 * MAX_AGE, play))
        .unwrap();
    let mut mixer = Mixer::new(48000);
    current.drain(&mut mixer);
    assert!(mixer.voices.is_empty());
    assert!(route.play(play));
    current.drain(&mut mixer);
    assert_eq!(mixer.voices.len(), 1);
    let _busy = monitor.route.0.lock().unwrap();
    assert!(!route.play(play));
}

#[test]
fn details_never_fill_the_gameplay_queue() {
    let mut route = Route::default();
    *route.0.lock().unwrap() = Some(Sender::new());
    let mut sound = Play {
        tone: super::Tone::LAND,
        gains: [0.1; 2],
        priority: Priority::Detail,
    };
    assert_eq!(
        (0..10000).filter(|_| route.play(sound)).count(),
        DETAIL_LIMIT
    );
    sound.priority = Priority::Normal;
    assert_eq!(
        (0..100).filter(|_| route.play(sound)).count(),
        QUEUE_CAPACITY
    );
}
