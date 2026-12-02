//! Canvas drawings: the pill with its flared ears, the audio bars, and text measuring.

use cosmic::iced::advanced::graphics::text::Paragraph;
use cosmic::iced::advanced::text::{self as core_text, Paragraph as _};
use cosmic::iced::widget::canvas::{self, path, Frame, Geometry, Path};
use cosmic::iced::{border, mouse, Color, Font, Pixels, Point, Rectangle, Renderer, Size, Vector};

pub const EAR: f32 = 10.0;

/// Width of a single line of text, for sizing the pill before it is laid out.
pub fn text_width(content: &str, size: f32, font: Font) -> f32 {
    if content.is_empty() {
        return 0.0;
    }
    let paragraph = Paragraph::with_text(core_text::Text {
        content,
        bounds: Size::new(f32::INFINITY, f32::INFINITY),
        size: Pixels(size),
        line_height: core_text::LineHeight::default(),
        font,
        align_x: core_text::Alignment::Default,
        align_y: cosmic::iced::alignment::Vertical::Top,
        shaping: core_text::Shaping::Advanced,
        wrapping: core_text::Wrapping::None,
        ellipsize: core_text::Ellipsize::None,
    });
    paragraph.min_bounds().width.ceil()
}

/// Cuts text to fit a width, ending in an ellipsis.
pub fn fit(content: &str, size: f32, font: Font, max: f32) -> String {
    if text_width(content, size, font) <= max {
        return content.to_string();
    }
    let chars: Vec<char> = content.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let candidate: String = chars[..mid].iter().collect::<String>() + "…";
        if text_width(&candidate, size, font) <= max {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    chars[..lo].iter().collect::<String>().trim_end().to_string() + "…"
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
    /// Vertical panels: a free-standing capsule.
    None,
}

/// The black body with square corners against the panel edge, rounded ones away from it, and
/// two flared ears that blend it into the edge. Scale pivots on the edge's center like GNOME's.
pub struct Pill {
    pub width: f32,
    pub height: f32,
    pub radius: f32,
    pub scale: f32,
    pub edge: Edge,
}

impl<Message> canvas::Program<Message, cosmic::Theme> for Pill {
    type State = ();

    fn draw(&self, _: &(), renderer: &Renderer, _: &cosmic::Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let (w, h, r) = (self.width.max(1.0), self.height.max(1.0), self.radius.max(0.0).min(self.height / 2.0));
        let left = (bounds.width - w) / 2.0;
        let top = match self.edge {
            Edge::Top => 0.0,
            Edge::Bottom => bounds.height - h,
            Edge::None => (bounds.height - h) / 2.0,
        };
        let pivot = Point::new(bounds.width / 2.0, match self.edge {
            Edge::Top => 0.0,
            Edge::Bottom => bounds.height,
            Edge::None => bounds.height / 2.0,
        });
        frame.translate(Vector::new(pivot.x, pivot.y));
        frame.scale(self.scale);
        frame.translate(Vector::new(-pivot.x, -pivot.y));

        let radius = match self.edge {
            Edge::Top => border::Radius { top_left: 0.0, top_right: 0.0, bottom_right: r, bottom_left: r },
            Edge::Bottom => border::Radius { top_left: r, top_right: r, bottom_right: 0.0, bottom_left: 0.0 },
            Edge::None => border::Radius::from(r),
        };
        let body = Path::new(|b| b.rounded_rectangle(Point::new(left, top), Size::new(w, h), radius));
        frame.fill(&body, Color::BLACK);

        if self.edge != Edge::None {
            let ear = EAR.min(h);
            let y0 = if self.edge == Edge::Top { 0.0 } else { bounds.height };
            let dy = if self.edge == Edge::Top { 1.0 } else { -1.0 };
            for side in [-1.0f32, 1.0] {
                // The corner touching the body, the corner on the panel edge away from it, and a
                // concave quarter circle between them.
                let inner_x = if side < 0.0 { left } else { left + w };
                let outer_x = inner_x + side * ear;
                let path = Path::new(|b| {
                    b.move_to(Point::new(inner_x, y0));
                    b.line_to(Point::new(outer_x, y0));
                    b.arc_to(Point::new(inner_x, y0), Point::new(inner_x, y0 + dy * ear), ear);
                    b.line_to(Point::new(inner_x, y0 + dy * ear));
                    b.close();
                });
                frame.fill(&path, Color::BLACK);
            }
        }
        vec![frame.into_geometry()]
    }
}

/// Four bars bouncing while music plays: each scales 1 to 0.25 and back on a sine, with its own period.
pub struct Bars {
    pub phase_ms: f32,
    pub animate: bool,
}

pub const BARS_WIDTH: f32 = 4.0 * 3.0 + 3.0 * 2.0;

impl<Message> canvas::Program<Message, cosmic::Theme> for Bars {
    type State = ();

    fn draw(&self, _: &(), renderer: &Renderer, _: &cosmic::Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        for i in 0..4 {
            let scale = if self.animate {
                let period = 380.0 + i as f32 * 110.0;
                let t = (self.phase_ms / period) % 2.0;
                let t = if t > 1.0 { 2.0 - t } else { t };
                1.0 - 0.75 * crate::style::ease_in_out_sine(t)
            } else {
                1.0
            };
            let height = 12.0 * scale;
            let x = i as f32 * 5.0;
            let y = bounds.height / 2.0 + 6.0 - height;
            let bar = Path::new(|b| {
                b.rounded_rectangle(Point::new(x, y), Size::new(3.0, height), border::Radius::from(1.5f32.min(height / 2.0)))
            });
            frame.fill(&bar, Color::WHITE);
        }
        vec![frame.into_geometry()]
    }
}

#[allow(dead_code)]
fn _unused(_: path::Builder) {}
