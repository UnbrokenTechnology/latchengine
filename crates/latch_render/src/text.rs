//! Screen-space labels. Strings and masks change only on edits or a scale change.
use ab_glyph::{point, Font, FontRef, GlyphId, ScaleFont};
use latch_core::scheduler::Simulation;
use std::{
    fmt::Write,
    sync::atomic::{AtomicU64, Ordering},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Centre,
    BottomCentre,
}
fn version() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub struct Label {
    pub(crate) anchor: Anchor,
    text: String,
    pub(crate) revision: u64,
    binding: Option<Binding>,
}
struct Binding {
    prefix: String,
    read: Box<dyn Fn(&Simulation) -> u64>,
    last: Option<u64>,
}
impl Label {
    pub fn new(anchor: Anchor, text: impl Into<String>) -> Self {
        Self {
            anchor,
            text: text.into(),
            revision: version(),
            binding: None,
        }
    }
    pub fn bound(
        anchor: Anchor,
        prefix: impl Into<String>,
        read: impl Fn(&Simulation) -> u64 + 'static,
    ) -> Self {
        let mut label = Self::new(anchor, "");
        label.binding = Some(Binding {
            prefix: prefix.into(),
            read: Box::new(read),
            last: None,
        });
        label
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn set(&mut self, text: &str) {
        if self.text != text {
            self.text.clear();
            self.text.push_str(text);
            self.revision = version();
        }
    }
    fn refresh(&mut self, s: &Simulation) {
        if let Some(b) = &mut self.binding {
            let value = (b.read)(s);
            if b.last != Some(value) {
                self.text.clear();
                write!(self.text, "{}{value}", b.prefix).unwrap();
                self.revision = version();
                b.last = Some(value);
            }
        }
    }
}
#[derive(Default)]
pub struct Hud {
    pub labels: Vec<Label>,
    notice: Option<(Label, u64)>,
    restores: u64,
}
impl Hud {
    pub fn message(&mut self, text: &str, tick: u64) {
        let (label, end) = self
            .notice
            .get_or_insert_with(|| (Label::new(Anchor::BottomCentre, ""), 0));
        label.set(text);
        *end = tick + 40;
    }
    pub(crate) fn refresh(&mut self, s: &Simulation) {
        if self.restores != s.restore_count()
            || self
                .notice
                .as_ref()
                .is_some_and(|(_, end)| s.tick_number() >= *end)
        {
            self.notice = None;
        }
        self.restores = s.restore_count();
        for label in &mut self.labels {
            label.refresh(s);
        }
    }
    pub(crate) fn visible(&self) -> impl Iterator<Item = &Label> {
        self.labels
            .iter()
            .chain(self.notice.iter().map(|n| &n.0))
            .filter(|l| !l.text.is_empty())
    }
}

pub(crate) fn font() -> FontRef<'static> {
    FontRef::try_from_slice(include_bytes!("../font/AtkinsonHyperlegible-Bold.ttf")).unwrap()
}
fn glyph(font: &FontRef, c: char) -> GlyphId {
    let id = font.glyph_id(c);
    if id.0 == 0 {
        font.glyph_id('?')
    } else {
        id
    }
}

/// R8 coverage for a single line. Long lines fit the safe width.
pub(crate) fn raster(font: &FontRef, text: &str, w: u32, h: u32, pixels: &mut Vec<u8>) -> u32 {
    let mut size = h as f32 * 0.68;
    let padding = h as f32 * 0.36;
    let scaled = font.as_scaled(size);
    let width = text
        .chars()
        .map(|c| scaled.h_advance(glyph(font, c)))
        .sum::<f32>();
    if width > 0. {
        size *= ((w as f32 - padding * 2.).max(1.) / width).min(1.);
    }
    let scaled = font.as_scaled(size);
    let mut x = padding;
    let baseline = ((h as f32 - scaled.height()) * 0.5 + scaled.ascent()).round();
    pixels.clear();
    pixels.resize(w as usize * h as usize, 0);
    for c in text.chars() {
        let id = glyph(font, c);
        if let Some(outline) =
            font.outline_glyph(id.with_scale_and_position(size, point(x.round(), baseline)))
        {
            let bounds = outline.px_bounds();
            outline.draw(|dx, dy, coverage| {
                let px = bounds.min.x as i32 + dx as i32;
                let py = bounds.min.y as i32 + dy as i32;
                if (0..w as i32).contains(&px) && (0..h as i32).contains(&py) {
                    let a = &mut pixels[py as usize * w as usize + px as usize];
                    *a = (*a).max((coverage * 255.) as u8);
                }
            });
        }
        x += scaled.h_advance(id);
    }
    ((x + padding).ceil() as u32).min(w)
}

pub(crate) fn rect(anchor: Anchor, [w, h]: [u32; 2], size: [u32; 2], margin: u32) -> [f32; 4] {
    let [width, height] = size;
    let x = match anchor {
        Anchor::TopLeft | Anchor::BottomLeft => margin,
        Anchor::TopRight | Anchor::BottomRight => width - w - margin,
        _ => (width - w) / 2,
    };
    let y = match anchor {
        Anchor::TopLeft | Anchor::TopRight => margin,
        Anchor::Centre => (height - h) / 2,
        _ => height - h - margin,
    };
    [
        2. * x as f32 / width as f32 - 1.,
        1. - 2. * y as f32 / height as f32,
        2. * w as f32 / width as f32,
        -2. * h as f32 / height as f32,
    ]
}

#[test]
fn missing_glyph_and_bound_label() {
    let f = font();
    assert_eq!(glyph(&f, '🪐'), glyph(&f, '?'));
    for c in "Score 123 Café ¡Niño! Ö Ä ß Ø À ç".chars() {
        assert_ne!(f.glyph_id(c).0, 0);
    }
    let mut label = Label::bound(Anchor::TopLeft, "Score  ", |s| s.tick_number());
    let mut game = latch_core::Game::new();
    label.refresh(game.simulation());
    let rev = label.revision;
    label.refresh(game.simulation());
    assert_eq!(label.revision, rev);
    game.step().unwrap();
    label.refresh(game.simulation());
    assert_eq!(label.text(), "Score  1");
    assert_ne!(label.revision, rev);
}
