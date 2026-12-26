//! Screen-space labels. Strings and masks change only on edits or pixel scale change.
use ab_glyph::{point, Font, FontRef, GlyphId, ScaleFont};
use latch_core::scheduler::Simulation;
use std::{
    fmt::Write,
    sync::atomic::{AtomicU64, Ordering},
};

const STACK_GAP_DIVISOR: u32 = 3;
const NOTICE_TICKS: u64 = 40;
const FONT_SCALE: f32 = 0.68;
const SIDE_PADDING: f32 = 0.36;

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
    fn refresh(&mut self, state: &Simulation) {
        if let Some(binding) = &mut self.binding {
            let value = (binding.read)(state);
            if binding.last != Some(value) {
                self.text.clear();
                write!(self.text, "{}{value}", binding.prefix).unwrap();
                self.revision = version();
                binding.last = Some(value);
            }
        }
    }
}
#[derive(Default)]
pub struct Hud {
    pub labels: Vec<Label>,
    /// A message and the tick it goes away. Kept without text after that.
    notice: Option<(Label, u64)>,
    world_id: Option<(u64, u64)>,
}
impl Hud {
    pub fn notice(&self) -> Option<&str> {
        let text = self.notice.as_ref().map(|(label, _)| label.text());
        text.filter(|text| !text.is_empty())
    }
    pub fn message(&mut self, text: &str, tick: u64) {
        let (label, end) = self
            .notice
            .get_or_insert_with(|| (Label::new(Anchor::BottomCentre, ""), 0));
        label.set(text);
        *end = tick.saturating_add(NOTICE_TICKS);
    }
    pub(crate) fn refresh(&mut self, state: &Simulation) {
        if self.world_id != Some(state.local_world_id())
            || self
                .notice
                .as_ref()
                .is_some_and(|(_, end)| state.tick_number() >= *end)
        {
            if let Some((label, _)) = &mut self.notice {
                label.set("");
            }
        }
        self.world_id = Some(state.local_world_id());
        for label in &mut self.labels {
            label.refresh(state);
        }
    }
    pub(crate) fn visible(&self) -> impl Iterator<Item = &Label> {
        self.labels
            .iter()
            .chain(self.notice.iter().map(|notice| &notice.0))
            .filter(|label| !label.text.is_empty())
    }
}

pub(crate) fn font() -> FontRef<'static> {
    FontRef::try_from_slice(include_bytes!("../font/AtkinsonHyperlegible-Bold.ttf")).unwrap()
}
fn glyph(font: &FontRef, character: char) -> GlyphId {
    let id = font.glyph_id(character);
    if id.0 == 0 {
        font.glyph_id('?')
    } else {
        id
    }
}

/// R8 coverage for a single line. Long lines fit the safe width.
pub(crate) fn raster(
    font: &FontRef,
    text: &str,
    panel_width: u32,
    panel_height: u32,
    pixels: &mut Vec<u8>,
) -> u32 {
    let mut size = panel_height as f32 * FONT_SCALE;
    let padding = panel_height as f32 * SIDE_PADDING;
    let scaled = font.as_scaled(size);
    let line_width = text
        .chars()
        .map(|character| scaled.h_advance(glyph(font, character)))
        .sum::<f32>();
    if line_width > 0. {
        size *= ((panel_width as f32 - padding * 2.).max(1.) / line_width).min(1.);
    }
    let scaled = font.as_scaled(size);
    let mut x = padding;
    let baseline = ((panel_height as f32 - scaled.height()) * 0.5 + scaled.ascent()).round();
    pixels.clear();
    pixels.resize(panel_width as usize * panel_height as usize, 0);
    for character in text.chars() {
        let id = glyph(font, character);
        if let Some(outline) =
            font.outline_glyph(id.with_scale_and_position(size, point(x.round(), baseline)))
        {
            let bounds = outline.px_bounds();
            outline.draw(|dx, dy, coverage| {
                let px = bounds.min.x as i32 + dx as i32;
                let py = bounds.min.y as i32 + dy as i32;
                if (0..panel_width as i32).contains(&px) && (0..panel_height as i32).contains(&py) {
                    let pixel = &mut pixels[py as usize * panel_width as usize + px as usize];
                    *pixel = (*pixel).max((coverage * 255.) as u8);
                }
            });
        }
        x += scaled.h_advance(id);
    }
    ((x + padding).ceil() as u32).min(panel_width)
}

pub(crate) fn rect(
    anchor: Anchor,
    [panel_width, panel_height]: [u32; 2],
    size: [u32; 2],
    margin: u32,
    row: u32,
    rows: u32,
) -> [f32; 4] {
    let [width, height] = size;
    let x = match anchor {
        Anchor::TopLeft | Anchor::BottomLeft => margin,
        Anchor::TopRight | Anchor::BottomRight => width - panel_width - margin,
        _ => (width - panel_width) / 2,
    };
    let gap = (margin / STACK_GAP_DIVISOR).min(
        (height - 2 * margin).saturating_sub(panel_height * rows) / rows.saturating_sub(1).max(1),
    );
    let stride = panel_height + gap;
    let offset = row * stride;
    let y = match anchor {
        Anchor::TopLeft | Anchor::TopRight => margin + offset,
        Anchor::Centre => height.saturating_sub(panel_height + stride * (rows - 1)) / 2 + offset,
        _ => height.saturating_sub(panel_height + margin + offset),
    };
    [
        2. * x as f32 / width as f32 - 1.,
        1. - 2. * y as f32 / height as f32,
        2. * panel_width as f32 / width as f32,
        -2. * panel_height as f32 / height as f32,
    ]
}

#[test]
fn missing_glyph_and_bound_label() {
    let font_face = font();
    assert_eq!(glyph(&font_face, '🪐'), glyph(&font_face, '?'));
    for character in "Score 123 Café ¡Niño! Ö Ä ß Ø À ç".chars() {
        assert_ne!(font_face.glyph_id(character).0, 0);
    }
    let mut label = Label::bound(Anchor::TopLeft, "Score  ", |state| state.tick_number());
    let mut game = latch_core::Game::new();
    label.refresh(game.simulation());
    let revision = label.revision;
    label.refresh(game.simulation());
    assert_eq!(label.revision, revision);
    game.step().unwrap();
    label.refresh(game.simulation());
    assert_eq!(label.text(), "Score  1");
    assert_ne!(label.revision, revision);
}

#[test]
fn a_message_goes_away_and_the_next_one_shows() {
    let mut game = latch_core::Game::new();
    let mut hud = Hud::default();
    hud.refresh(game.simulation());
    for text in ["+1", "+1", "Back at start"] {
        hud.message(text, game.simulation().tick_number());
        for _ in 0..NOTICE_TICKS {
            assert_eq!(hud.notice(), Some(text));
            assert_eq!(hud.visible().count(), 1);
            game.step().unwrap();
            hud.refresh(game.simulation());
        }
        assert_eq!(hud.notice(), None);
        assert_eq!(hud.visible().count(), 0);
    }
}
