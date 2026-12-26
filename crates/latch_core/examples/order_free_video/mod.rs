//! A small software canvas and an ffmpeg pipe with text captions.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};

pub const WIDTH: usize = 1920;
pub const HEIGHT: usize = 1080;
pub const FPS: usize = 60;

pub type Color = [u8; 3];

pub struct Canvas {
    pixels: Vec<u8>,
}

impl Canvas {
    pub fn new(background: Color) -> Self {
        let mut canvas = Self { pixels: vec![0; WIDTH * HEIGHT * 3] };
        canvas.clear(background);
        canvas
    }

    pub fn clear(&mut self, color: Color) {
        for pixel in self.pixels.as_chunks_mut::<3>().0 {
            *pixel = color;
        }
    }

    /// Mix `color` into a pixel; `cover` in 0..=1.
    fn blend(&mut self, x: i32, y: i32, color: Color, cover: f32) {
        if x < 0 || y < 0 || x >= WIDTH as i32 || y >= HEIGHT as i32 || cover <= 0.0 {
            return;
        }
        let at = (y as usize * WIDTH + x as usize) * 3;
        for (p, c) in self.pixels[at..at + 3].iter_mut().zip(color) {
            *p = (f32::from(*p) + (f32::from(c) - f32::from(*p)) * cover.min(1.0)) as u8;
        }
    }

    /// A filled rectangle with smooth left and right edges.
    pub fn rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: Color, alpha: f32) {
        for y in y0.round() as i32..y1.round() as i32 {
            for x in x0.floor() as i32..x1.ceil() as i32 {
                let cover = (x1.min(x as f32 + 1.0) - x0.max(x as f32)).clamp(0.0, 1.0);
                self.blend(x, y, color, cover * alpha);
            }
        }
    }

    /// A rectangle's outline, `w` pixels thick, inside its edges.
    pub fn outline(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, w: f32, color: Color) {
        self.rect(x0, y0, x1, y0 + w, color, 1.0);
        self.rect(x0, y1 - w, x1, y1, color, 1.0);
        self.rect(x0, y0 + w, x0 + w, y1 - w, color, 1.0);
        self.rect(x1 - w, y0 + w, x1, y1 - w, color, 1.0);
    }

    /// A disc with a darker rim; hollow ones show only the rim.
    pub fn disc(&mut self, cx: f32, cy: f32, r: f32, color: Color, hollow: bool) {
        let rim = color.map(|c| (f32::from(c) * if hollow { 1.0 } else { 0.55 }) as u8);
        for y in (cy - r - 1.0) as i32..=(cy + r + 1.0) as i32 {
            for x in (cx - r - 1.0) as i32..=(cx + r + 1.0) as i32 {
                let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
                let inside = (r - d + 0.5).clamp(0.0, 1.0);
                if hollow {
                    self.blend(x, y, [24, 27, 36], inside);
                    self.blend(x, y, rim, inside * (d - r + 2.5).clamp(0.0, 1.0));
                } else {
                    self.blend(x, y, rim, inside);
                    self.blend(x, y, color, (r - 1.5 - d + 0.5).clamp(0.0, 1.0));
                }
            }
        }
    }
}

/// A caption: where (top-left corner), how big, what color (RGB), and text.
#[derive(Clone, PartialEq)]
pub struct Caption {
    pub x: i32,
    pub y: i32,
    pub size: i32,
    pub color: Color,
    pub text: String,
}

pub fn caption(x: i32, y: i32, size: i32, color: Color, text: impl Into<String>) -> Caption {
    Caption { x, y, size, color, text: text.into() }
}

/// Frames go to ffmpeg as they are drawn; captions are burned in at the end.
pub struct Video {
    child: Child,
    stdin: ChildStdin,
    raw: PathBuf,
    out: PathBuf,
    frames: usize,
    /// (first frame, one past the last, caption).
    captions: Vec<(usize, usize, Caption)>,
}

impl Video {
    pub fn create(out: &Path) -> Self {
        let raw = out.with_extension("raw.mp4");
        let mut child = Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgb24"])
            .args(["-s", &format!("{WIDTH}x{HEIGHT}"), "-framerate", &FPS.to_string(), "-i", "-"])
            .args(["-c:v", "libx264", "-preset", "ultrafast", "-qp", "0"])
            .arg(&raw)
            .stdin(Stdio::piped())
            .spawn()
            .expect("cannot start ffmpeg");
        let stdin = child.stdin.take().unwrap();
        Self { child, stdin, raw, out: out.into(), frames: 0, captions: Vec::new() }
    }

    /// Append a frame, shown `repeat` times, with these captions.
    pub fn push(&mut self, canvas: &Canvas, captions: &[Caption], repeat: usize) {
        for _ in 0..repeat {
            self.stdin.write_all(&canvas.pixels).expect("ffmpeg stopped");
        }
        let end = self.frames + repeat;
        for caption in captions {
            match self.captions.iter_mut().rev().take(64).find(|(_, to, c)| *to == self.frames && c == caption) {
                Some(shown) => shown.1 = end,
                None => self.captions.push((self.frames, end, caption.clone())),
            }
        }
        self.frames = end;
    }

    pub fn seconds(&self) -> f64 {
        self.frames as f64 / FPS as f64
    }

    pub fn finish(self) {
        let Self { mut child, stdin, raw, out, captions, .. } = self;
        drop(stdin);
        assert!(child.wait().expect("ffmpeg failed").success(), "ffmpeg failed");
        let overlay = out.with_extension("ass");
        std::fs::write(&overlay, ass(&captions)).expect("cannot write captions");
        let status = Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error", "-i"])
            .arg(&raw)
            .args(["-vf", &format!("ass={}", overlay.display())])
            .args(["-c:v", "libx264", "-profile:v", "high", "-level", "4.2", "-preset", "medium", "-crf", "19"])
            .args(["-maxrate", "6M", "-bufsize", "12M", "-pix_fmt", "yuv420p", "-movflags", "+faststart"])
            .arg(&out)
            .status()
            .expect("cannot start ffmpeg");
        assert!(status.success(), "ffmpeg failed");
        std::fs::remove_file(raw).expect("cannot remove the intermediate video");
        std::fs::remove_file(overlay).expect("cannot remove the captions file");
    }
}

fn ass(captions: &[(usize, usize, Caption)]) -> String {
    let mut s = String::from(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\nWrapStyle: 2\n\n[V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, OutlineColour, BackColour, Bold, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: T,Helvetica Neue,40,&H00FFFFFF,&H00000000,&H00000000,-1,1,0,0,7,0,0,0,1\n\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    let time = |frame: usize| {
        let cs = (frame * 100).div_ceil(FPS);
        format!("{}:{:02}:{:02}.{:02}", cs / 360_000, cs / 6_000 % 60, cs / 100 % 60, cs % 100)
    };
    for (from, to, c) in captions {
        s += &format!(
            "Dialogue: 0,{},{},T,,0,0,0,,{{\\pos({},{})\\fs{}\\c&H{:02X}{:02X}{:02X}&}}{}\n",
            time(*from),
            time(*to),
            c.x,
            c.y,
            c.size,
            c.color[2],
            c.color[1],
            c.color[0],
            c.text
        );
    }
    s
}
