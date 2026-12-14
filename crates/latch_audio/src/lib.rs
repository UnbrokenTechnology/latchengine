//! Short procedural cues. All sample generation lives in the output callback
//! or in an offline Mixer. The simulation never opens or polls a device.
mod device;
pub use device::Device;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Effects,
    Music,
}
#[derive(Debug, Clone, Copy)]
pub struct Volumes {
    pub master: f32,
    pub effects: f32,
    pub music: f32,
}
impl Default for Volumes {
    fn default() -> Self {
        Self {
            master: 0.8,
            effects: 0.8,
            music: 0.5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tone {
    pub start_hz: u16,
    pub end_hz: u16,
    pub milliseconds: u16,
}
impl Tone {
    pub const fn new(start_hz: u16, end_hz: u16, milliseconds: u16) -> Self {
        Self {
            start_hz,
            end_hz,
            milliseconds,
        }
    }
    pub const PICKUP: Self = Self::new(740, 1480, 145);
    pub const JUMP: Self = Self::new(260, 620, 155);
    pub const LAND: Self = Self::new(170, 57, 125);
    pub const RETURN: Self = Self::new(490, 196, 300);
}
#[derive(Debug, Clone, Copy)]
pub struct Play {
    pub tone: Tone,
    pub gains: [f32; 2],
}
impl Play {
    /// Source displacement in metres and unit right vector of the listener.
    pub fn spatial(
        tone: Tone,
        group: Group,
        volume: Volumes,
        strength: f32,
        delta: [f32; 3],
        right: [f32; 3],
    ) -> Self {
        let distance = delta.iter().map(|v| v * v).sum::<f32>().sqrt();
        let pan = (delta.iter().zip(right).map(|(a, b)| a * b).sum::<f32>() / distance.max(1.))
            .clamp(-1., 1.);
        let bus = match group {
            Group::Effects => volume.effects,
            Group::Music => volume.music,
        };
        let level = volume.master.clamp(0., 1.) * bus.clamp(0., 1.) * strength.clamp(0., 1.)
            / (1. + 0.15 * distance);
        Self {
            tone,
            gains: [
                level * (0.5 - 0.45 * pan).sqrt(),
                level * (0.5 + 0.45 * pan).sqrt(),
            ],
        }
    }
}
/// Custom backends must enqueue without blocking. False means dropped.
pub trait Output {
    fn play(&mut self, sound: Play) -> bool;
}
struct Voice {
    play: Play,
    frame: u32,
    frames: u32,
}

/// No unbounded queue or replacement clicks. Drop a fifth copy of a sound
/// or a seventeenth concurrent voice. A soft limiter bounds the stereo sum.
pub struct Mixer {
    rate: u32,
    voices: Vec<Voice>,
}
impl Mixer {
    pub fn new(rate: u32) -> Self {
        Self {
            rate,
            voices: Vec::with_capacity(16),
        }
    }
    pub fn next_frame(&mut self) -> [f32; 2] {
        let mut mix = [0.; 2];
        self.voices.retain_mut(|voice| {
            let tone = voice.play.tone;
            let phase = voice.frame as f32 / (voice.frames - 1) as f32;
            let t = voice.frame as f32 / self.rate as f32;
            let hz =
                tone.start_hz as f32 + (tone.end_hz as f32 - tone.start_hz as f32) * phase * 0.5;
            // Integrate a linear chirp, fading in over 5 ms and ending at zero.
            let envelope = (t * 200.).min(1.) * (1. - phase).powi(2);
            let wave = (std::f32::consts::TAU * t * hz).sin();
            let sample = 0.43 * envelope * wave;
            for (channel, gain) in mix.iter_mut().zip(voice.play.gains) {
                *channel += sample * gain;
            }
            voice.frame += 1;
            voice.frame < voice.frames
        });
        mix.map(|x| 0.85 * x.tanh())
    }
}
impl Output for Mixer {
    fn play(&mut self, sound: Play) -> bool {
        if self.voices.len() >= 16
            || self
                .voices
                .iter()
                .filter(|v| v.play.tone == sound.tone)
                .count()
                >= 4
            || !sound.gains.iter().all(|x| x.is_finite())
            || sound.gains == [0., 0.]
        {
            return false;
        }
        let frames = (u64::from(self.rate) * u64::from(sound.tone.milliseconds) / 1000) as u32;
        if frames < 2 {
            return false;
        }
        self.voices.push(Voice {
            play: sound,
            frame: 0,
            frames,
        });
        true
    }
}

#[test]
fn positional_limits_groups_and_envelope() {
    let play = |group, v, x| Play::spatial(Tone::PICKUP, group, v, 1., [x, 0., 0.], [1., 0., 0.]);
    let near = play(Group::Effects, Volumes::default(), 1.);
    assert!(
        near.gains[1] > near.gains[0]
            && near.gains[1] > play(Group::Effects, Volumes::default(), 20.).gains[1]
    );
    assert_eq!(
        play(
            Group::Music,
            Volumes {
                music: 0.,
                ..Default::default()
            },
            0.
        )
        .gains,
        [0.; 2]
    );
    let mut mixer = Mixer::new(48000);
    assert_eq!((0..500).filter(|_| mixer.play(near)).count(), 4);
    assert_eq!(mixer.next_frame(), [0.; 2]);
    for _ in 1..6959 {
        assert!(mixer.next_frame().iter().all(|v| v.abs() <= 0.85));
    }
    assert_eq!(mixer.next_frame(), [0.; 2]);
    assert!(mixer.voices.is_empty());
}
