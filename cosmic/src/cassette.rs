//! The Media tab's cassette, a copy of dqnamo's Cassette Player scaled to 0.7. Port of the
//! Cairo drawing in `media.js`: shell, screws, label, reel window, spinning hubs, progress and
//! text are drawn here; the three round buttons are real buttons laid on top by the app.

use std::f32::consts::PI;

use cosmic::iced::font::Weight;
use cosmic::iced::widget::canvas::{self, gradient, Frame, Geometry, Path, Stroke, Text};
use cosmic::iced::{alignment, border, mouse, Color, Point, Rectangle, Renderer, Size, Vector};

use crate::draw::fit;
use crate::style::{hex, mono, rgba, white};

pub const W: f32 = 372.0;
pub const H: f32 = 236.0;
const LX: f32 = 32.0;
const LY: f32 = 22.0;
const LW: f32 = W - 64.0;
const LH: f32 = 157.0;
pub const BAY_X: f32 = W * 0.27;
pub const BAY_W: f32 = W * 0.46;
pub const BAY_H: f32 = 38.0;
pub const BAY_Y: f32 = H - 8.0 - BAY_H;
const TRACK: Rectangle = Rectangle { x: LX + 13.0, y: LY + 108.0, width: LW - 26.0, height: 20.0 };
const INK: Color = rgba(0x20, 0x20, 0x20, 1.0);

pub struct Cassette<M> {
    pub title: String,
    pub artist: String,
    pub source: String,
    pub elapsed: String,
    pub length: String,
    pub progress: f32,
    /// Reel angle in radians.
    pub angle: f32,
    pub on_seek: Option<fn(f32) -> M>,
}

fn round_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Path {
    Path::new(|b| b.rounded_rectangle(Point::new(x, y), Size::new(w, h), border::Radius::from(r)))
}

fn linear(start: Point, end: Point, stops: &[(f32, Color)]) -> gradient::Linear {
    stops.iter().fold(gradient::Linear::new(start, end), |g, &(o, c)| g.add_stop(o, c))
}

fn screw(frame: &mut Frame, x: f32, y: f32) {
    let r = 6.0;
    let disc = Path::circle(Point::new(x, y), r);
    // Cairo used a radial highlight up and to the left; a diagonal ramp reads the same at 12px.
    frame.fill(
        &disc,
        linear(
            Point::new(x - r * 0.6, y - r * 0.8),
            Point::new(x + r * 0.6, y + r * 0.8),
            &[(0.0, hex("#5f5f5c")), (0.48, hex("#30302e")), (0.78, hex("#171716")), (1.0, hex("#171716"))],
        ),
    );
    frame.stroke(&disc, Stroke::default().with_color(hex("#060606")).with_width(1.0));
    for a in [PI / 4.0, -PI / 4.0] {
        let (dx, dy) = (a.cos() * r * 0.64, a.sin() * r * 0.64);
        let line = Path::line(Point::new(x - dx, y - dy), Point::new(x + dx, y + dy));
        frame.stroke(&line, Stroke::default().with_color(hex("#1d1d1b")).with_width(1.7));
    }
}

/// Reel hub in a 100-unit box, as in the original SVG: white disc, six teeth, dark rim.
fn reel(frame: &mut Frame, x: f32, y: f32, radius: f32, angle: f32) {
    frame.with_save(|frame| {
        frame.translate(Vector::new(x, y));
        frame.scale(radius / 50.0);
        frame.rotate(angle);
        frame.fill(&Path::circle(Point::ORIGIN, 48.0), hex("#fcfcfc"));
        for i in 0..6 {
            frame.with_save(|frame| {
                frame.rotate(i as f32 * PI / 3.0);
                frame.fill(&round_rect(-4.0, -47.0, 8.0, 11.0, 2.0), hex("#1b1a18"));
            });
        }
        frame.stroke(&Path::circle(Point::ORIGIN, 48.0), Stroke::default().with_color(hex("#1b1a18")).with_width(3.0));
    });
}

fn text(frame: &mut Frame, content: String, x: f32, y: f32, size: f32, color: Color, font: cosmic::iced::Font, align_right: bool) {
    frame.fill_text(Text {
        content,
        position: Point::new(x, y),
        color,
        size: size.into(),
        font,
        align_x: if align_right { cosmic::iced::advanced::text::Alignment::Right } else { cosmic::iced::advanced::text::Alignment::Left },
        align_y: alignment::Vertical::Top,
        ..Text::default()
    });
}

impl<M> canvas::Program<M, cosmic::Theme> for Cassette<M> {
    type State = ();

    fn update(&self, _: &mut (), event: &canvas::Event, bounds: Rectangle, cursor: mouse::Cursor) -> Option<canvas::Action<M>> {
        let on_seek = self.on_seek?;
        if let canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event {
            let at = cursor.position_in(bounds)?;
            if TRACK.contains(at) {
                let fraction = ((at.x - TRACK.x) / TRACK.width).clamp(0.0, 1.0);
                return Some(canvas::Action::publish(on_seek(fraction)).and_capture());
            }
        }
        None
    }

    fn mouse_interaction(&self, _: &(), bounds: Rectangle, cursor: mouse::Cursor) -> mouse::Interaction {
        match cursor.position_in(bounds) {
            Some(at) if self.on_seek.is_some() && TRACK.contains(at) => mouse::Interaction::Pointer,
            _ => mouse::Interaction::default(),
        }
    }

    fn draw(&self, _: &(), renderer: &Renderer, _: &cosmic::Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let f = &mut frame;

        // Shell: dark plastic, 165deg gradient, hairline inner frame.
        let shell = round_rect(0.5, 0.5, W - 1.0, H - 1.0, 13.0);
        f.fill(&shell, linear(Point::ORIGIN, Point::new(W * 0.27, H), &[(0.0, hex("#373735")), (0.52, hex("#20201f")), (1.0, hex("#0e0e0d"))]));
        f.stroke(&shell, Stroke::default().with_color(hex("#050505")).with_width(1.0));
        let lip = round_rect(1.5, 1.5, W - 3.0, H - 3.0, 12.0);
        f.stroke(&lip, Stroke {
            style: canvas::Style::Gradient(linear(Point::ORIGIN, Point::new(0.0, 6.0), &[(0.0, white(0.2)), (1.0, white(0.0))]).into()),
            width: 1.0,
            ..Stroke::default()
        });
        f.stroke(&round_rect(4.5, 4.5, W - 9.0, H - 9.0, 9.0), Stroke::default().with_color(white(0.12)).with_width(1.0));
        for (x, y) in [(15.5, 15.5), (W - 15.5, 15.5), (15.5, H - 15.5), (W - 15.5, H - 15.5)] {
            screw(f, x, y);
        }

        // Label with the three colour stripes behind the reel window.
        f.fill(&round_rect(LX, LY, LW, LH, 9.0), hex("#fcfcfc"));
        for (i, color) in ["#22c55e", "#14b8a6", "#3b82f6"].iter().enumerate() {
            f.fill_rectangle(Point::new(LX, LY + 61.0 + i as f32 * 10.0), Size::new(LW, 7.0), hex(color));
        }

        // Reel window capsule.
        let (cx, cw, cy, ch) = (LX + LW * 0.175, LW * 0.65, LY + 52.0, 46.0);
        f.fill(&round_rect(cx - 3.0, cy - 3.0, cw + 6.0, ch + 6.0, (ch + 6.0) / 2.0), hex("#fcfcfc"));
        let capsule = round_rect(cx, cy, cw, ch, ch / 2.0);
        f.fill(&capsule, hex("#1b1a18"));
        f.fill(&capsule, linear(Point::new(0.0, cy), Point::new(0.0, cy + ch), &[(0.0, white(0.13)), (0.45, white(0.0))]));

        // Tape window: spools grow and shrink with progress, five guide lines on top.
        let (tx, tw, ty, th) = (cx + cw * 0.28, cw * 0.44, cy + ch * 0.12, ch * 0.76);
        let (left_reel, right_reel, mid) = (cx + ch / 2.0, cx + cw - ch / 2.0, cy + ch / 2.0);
        let window = Rectangle::new(Point::new(tx, ty), Size::new(tw, th));
        let progress = self.progress.clamp(0.0, 1.0);
        f.with_clip(window, |f| {
            // Inside a clip the origin is the clip's corner.
            let o = Vector::new(-tx, -ty);
            let at = |x: f32, y: f32| Point::new(x, y) + o;
            f.fill(&round_rect(0.0, 0.0, tw, th, 3.0), hex("#393631"));
            for (x, scale) in [(left_reel, 1.0 - progress * 0.4), (right_reel, 0.6 + progress * 0.4)] {
                let r = th * 1.8 * scale;
                f.fill(&Path::circle(at(x, mid), r), hex("#0d0d0d"));
                let mut ring = r - 2.0;
                while ring > 4.0 {
                    f.stroke(&Path::circle(at(x, mid), ring), Stroke::default().with_color(hex("#171717")).with_width(1.0));
                    ring -= 4.0;
                }
            }
            for i in 1..=5 {
                f.fill_rectangle(at(tx + tw * i as f32 / 6.0 - 1.0, mid - th * 0.21), Size::new(2.0, th * 0.42), rgba(224, 215, 195, 0.28));
            }
            f.fill_rectangle(Point::ORIGIN, Size::new(tw, th), linear(Point::ORIGIN, Point::new(0.0, th), &[(0.0, white(0.1)), (0.42, white(0.0))]));
        });
        f.stroke(&round_rect(tx, ty, tw, th, 3.0), Stroke::default().with_color(hex("#11100f")).with_width(2.0));
        for x in [left_reel, right_reel] {
            reel(f, x, mid, ch * 0.39, self.angle);
        }

        // Control bay: the trapezoid notch under the label.
        let bay = Path::new(|b| {
            b.move_to(Point::new(BAY_X + BAY_W * 0.13, BAY_Y));
            b.line_to(Point::new(BAY_X + BAY_W * 0.87, BAY_Y));
            b.line_to(Point::new(BAY_X + BAY_W, BAY_Y + BAY_H));
            b.line_to(Point::new(BAY_X, BAY_Y + BAY_H));
            b.close();
        });
        f.fill(&bay, linear(Point::new(0.0, BAY_Y), Point::new(0.0, BAY_Y + 10.0), &[(0.0, Color { a: 0.5, ..Color::BLACK }), (1.0, rgba(99, 99, 94, 0.2))]));

        // Label text.
        let kicker = mono(Weight::Bold);
        text(f, fit(&self.artist, 8.0, kicker, LW - 110.0), LX + 13.0, LY + 13.0, 8.0, Color { a: 0.85, ..INK }, kicker, false);
        let title_font = crate::style::bold();
        text(f, fit(&self.title, 15.0, title_font, LW - 100.0), LX + 13.0, LY + 25.0, 15.0, INK, title_font, false);
        let right = LX + LW - 13.0;
        let badge_w = crate::draw::text_width("SIDE A", 8.0, kicker) + 12.0;
        f.fill(&round_rect(right - badge_w, LY + 11.0, badge_w, 14.0, 7.0), INK);
        text(f, "SIDE A".into(), right - 6.0, LY + 13.0, 8.0, hex("#fcfcfc"), kicker, true);
        text(f, fit(&self.source, 7.0, kicker, 90.0), right, LY + 30.0, 7.0, Color { a: 0.7, ..INK }, kicker, true);

        // Progress: rail, fill, thumb.
        let x = ((TRACK.width - 13.0) * progress).round();
        f.fill(&round_rect(TRACK.x, TRACK.y + 9.0, TRACK.width, 3.0, 1.5), Color { a: 0.28, ..INK });
        f.fill(&round_rect(TRACK.x, TRACK.y + 9.0, x + 6.0, 3.0, 1.5), INK);
        f.fill(&Path::circle(Point::new(TRACK.x + x + 6.5, TRACK.y + 11.5), 7.5), rgba(37, 33, 29, 0.12));
        f.fill(&Path::circle(Point::new(TRACK.x + x + 6.5, TRACK.y + 10.5), 6.5), hex("#fcfcfc"));
        f.fill(&Path::circle(Point::new(TRACK.x + x + 6.5, TRACK.y + 10.5), 4.5), Color::WHITE);

        let time_font = crate::style::regular();
        text(f, self.elapsed.clone(), LX + 13.0, LY + 129.0, 10.0, INK, time_font, false);
        text(f, self.length.clone(), right, LY + 129.0, 10.0, INK, time_font, true);

        vec![frame.into_geometry()]
    }
}
