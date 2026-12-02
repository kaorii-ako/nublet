//! The look from `stylesheet.css`: a black island with white text, glassy cards, tactile buttons.
//! The island ignores the system theme on purpose, exactly like the GNOME version.

use std::sync::OnceLock;

use cosmic::iced::widget::{button, container};
use cosmic::iced::{border, gradient, Background, Border, Color, Font, Radians, Shadow, Vector};
use cosmic::iced::font::{Family, Weight};

pub const WHITE: Color = Color::WHITE;
pub const BLACK: Color = Color::BLACK;

pub const fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color {
    Color { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a }
}

pub const fn white(a: f32) -> Color {
    Color { r: 1.0, g: 1.0, b: 1.0, a }
}

pub fn hex(hex: &str) -> Color {
    let v = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0) as f32 / 255.0;
    Color::from_rgb(v(1), v(3), v(5))
}

pub const DIM: Color = white(0.6);
pub const MIC: Color = rgba(0xff, 0x9f, 0x0a, 1.0);
pub const CAMERA: Color = rgba(0x30, 0xd1, 0x58, 1.0);
pub const STATE_IDLE: Color = white(0.45);
pub const STATE_PERMISSION: Color = rgba(0xff, 0xb3, 0x40, 1.0);
pub const STATE_DONE: Color = rgba(0x4c, 0xd9, 0x64, 1.0);
pub const STATE_ERROR: Color = rgba(0xff, 0x5f, 0x57, 1.0);
pub const STATE_FEED: Color = rgba(0x64, 0xa8, 0xff, 1.0);
pub const DENY: Color = rgba(0xff, 0x6b, 0x63, 1.0);

/// Base text size; GNOME's top bar font is about 14.7px.
pub const TEXT: f32 = 14.0;
pub const SMALL: f32 = TEXT * 0.85;

static FAMILY: OnceLock<std::sync::Mutex<Option<&'static str>>> = OnceLock::new();

/// Sets the island font family; empty means the system font.
pub fn set_family(family: &str) {
    let family = family.replace(['"', '\'', ';', '{', '}', '\\'], "");
    let family = family.trim();
    let leaked: Option<&'static str> = (!family.is_empty()).then(|| &*Box::leak(family.to_string().into_boxed_str()));
    *FAMILY.get_or_init(Default::default).lock().unwrap() = leaked;
}

pub fn font(weight: Weight) -> Font {
    match *FAMILY.get_or_init(Default::default).lock().unwrap() {
        Some(name) => Font { family: Family::Name(name), weight, ..Font::DEFAULT },
        None => Font { weight, ..cosmic::font::default() },
    }
}

pub fn regular() -> Font {
    font(Weight::Normal)
}
pub fn medium() -> Font {
    font(Weight::Medium)
}
pub fn semibold() -> Font {
    font(Weight::Semibold)
}
pub fn bold() -> Font {
    font(Weight::Bold)
}
pub fn mono(weight: Weight) -> Font {
    Font { family: Family::Monospace, weight, ..Font::DEFAULT }
}

fn vertical(top: Color, bottom: Color) -> Background {
    Background::Gradient(gradient::Linear::new(Radians(std::f32::consts::PI)).add_stop(0.0, top).add_stop(1.0, bottom).into())
}

pub fn island(radius: f32) -> impl Fn(&cosmic::Theme) -> container::Style {
    move |_| container::Style {
        background: Some(BLACK.into()),
        text_color: Some(WHITE),
        icon_color: Some(WHITE),
        border: Border { radius: radius.into(), ..Border::default() },
        ..container::Style::default()
    }
}

pub fn card(_: &cosmic::Theme) -> container::Style {
    container::Style {
        background: Some(vertical(white(0.075), white(0.04))),
        border: Border { radius: 16.0.into(), width: 1.0, color: white(0.08) },
        text_color: Some(WHITE),
        icon_color: Some(WHITE),
        ..container::Style::default()
    }
}

pub fn filled(color: Color, radius: f32) -> impl Fn(&cosmic::Theme) -> container::Style {
    move |_| container::Style {
        background: Some(color.into()),
        border: Border { radius: radius.into(), ..Border::default() },
        ..container::Style::default()
    }
}

pub fn request_box(_: &cosmic::Theme) -> container::Style {
    container::Style {
        background: Some(Color { a: 0.35, ..BLACK }.into()),
        border: Border { radius: 8.0.into(), width: 1.0, color: white(0.06) },
        text_color: Some(white(0.88)),
        ..container::Style::default()
    }
}

fn base_button() -> button::Style {
    button::Style {
        background: None,
        border_radius: border::Radius::from(0.0),
        border_width: 0.0,
        border_color: Color::TRANSPARENT,
        icon_color: Some(WHITE),
        text_color: WHITE,
        border: Border::default(),
        shadow: Shadow::default(),
        snap: true,
    }
}

fn with_border(mut style: button::Style, radius: f32, width: f32, color: Color) -> button::Style {
    style.border = Border { radius: radius.into(), width, color };
    style.border_radius = radius.into();
    style.border_width = width;
    style.border_color = color;
    style
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Plain,
    Allow,
    Deny,
}

/// Tactile buttons: lit face, firm edge below; on press the edge vanishes.
pub fn action(kind: Action) -> impl Fn(&cosmic::Theme, button::Status) -> button::Style {
    move |_, status| {
        let pressed = matches!(status, button::Status::Pressed);
        let hovered = matches!(status, button::Status::Hovered);
        let (top, bottom, text, edge, border_color) = match kind {
            Action::Allow => {
                let (top, bottom) = if pressed {
                    (hex("#d0d0d5"), hex("#e4e4e8"))
                } else if hovered {
                    (WHITE, hex("#e8e8ec"))
                } else {
                    (WHITE, hex("#dcdce0"))
                };
                (top, bottom, BLACK, hex("#8e8e93"), white(0.5))
            }
            Action::Plain | Action::Deny => {
                let (top, bottom) = if pressed {
                    (white(0.10), white(0.16))
                } else if hovered {
                    (white(0.28), white(0.16))
                } else {
                    (white(0.20), white(0.11))
                };
                let text = if kind == Action::Deny { DENY } else { WHITE };
                (top, bottom, text, Color { a: 0.55, ..BLACK }, white(0.10))
            }
        };
        let mut style = with_border(base_button(), 99.0, 1.0, border_color);
        style.background = Some(vertical(top, bottom));
        style.text_color = text;
        style.icon_color = Some(text);
        style.shadow = if pressed {
            Shadow::default()
        } else {
            Shadow { color: edge, offset: Vector::new(0.0, 2.0), blur_radius: 0.0 }
        };
        if matches!(status, button::Status::Disabled) {
            style.text_color = Color { a: 0.45, ..text };
        }
        style
    }
}

/// Header tabs and the gear: dim until hovered, lit when checked.
pub fn tab(checked: bool) -> impl Fn(&cosmic::Theme, button::Status) -> button::Style {
    move |_, status| {
        let mut style = with_border(base_button(), 99.0, 0.0, Color::TRANSPARENT);
        let (fg, bg) = match status {
            button::Status::Pressed => (WHITE, Some(white(0.18))),
            _ if checked => (WHITE, Some(white(0.16))),
            button::Status::Hovered => (WHITE, Some(white(0.10))),
            _ => (DIM, None),
        };
        style.text_color = fg;
        style.icon_color = Some(fg);
        style.background = bg.map(Background::from);
        style
    }
}

pub fn segment(checked: bool) -> impl Fn(&cosmic::Theme, button::Status) -> button::Style {
    move |_, status| {
        let mut style = with_border(base_button(), 99.0, 0.0, Color::TRANSPARENT);
        if checked {
            style.background = Some(WHITE.into());
            style.text_color = BLACK;
            style.shadow = Shadow { color: hex("#8e8e93"), offset: Vector::new(0.0, 1.0), blur_radius: 0.0 };
        } else {
            style.text_color = if matches!(status, button::Status::Hovered | button::Status::Pressed) { WHITE } else { DIM };
        }
        style
    }
}

/// Clickable cards (clipboard entries, feed items) and the session name.
pub fn card_button(radius: f32, bordered: bool) -> impl Fn(&cosmic::Theme, button::Status) -> button::Style {
    move |_, status| {
        let mut style = with_border(base_button(), radius, if bordered { 1.0 } else { 0.0 }, white(0.08));
        let lit = matches!(status, button::Status::Hovered | button::Status::Pressed);
        style.background = Some(if !bordered {
            if lit { white(0.12).into() } else { Color::TRANSPARENT.into() }
        } else if lit {
            white(0.10).into()
        } else {
            vertical(white(0.075), white(0.04))
        });
        style
    }
}

/// The cassette's round control buttons.
pub fn tape_button(play: bool) -> impl Fn(&cosmic::Theme, button::Status) -> button::Style {
    move |_, status| {
        let (bg, border_color) = match (play, status) {
            (_, button::Status::Disabled) => (if play { hex("#8d8d86") } else { hex("#63635e") }, hex("#82827c")),
            (false, button::Status::Hovered) => (hex("#7c7b74"), hex("#82827c")),
            (false, button::Status::Pressed) => (hex("#57574f"), hex("#82827c")),
            (false, _) => (hex("#63635e"), hex("#82827c")),
            (true, button::Status::Hovered) => (hex("#82827c"), rgba(188, 187, 181, 0.5)),
            (true, button::Status::Pressed) => (hex("#74746d"), rgba(188, 187, 181, 0.5)),
            (true, _) => (hex("#8d8d86"), rgba(188, 187, 181, 0.5)),
        };
        let mut style = with_border(base_button(), 99.0, 1.0, border_color);
        style.background = Some(bg.into());
        let fg = if matches!(status, button::Status::Disabled) { rgba(253, 253, 252, 0.45) } else { hex("#fdfdfc") };
        style.text_color = fg;
        style.icon_color = Some(fg);
        style.shadow = if matches!(status, button::Status::Pressed) {
            Shadow::default()
        } else if play {
            Shadow { color: Color { a: 0.32, ..BLACK }, offset: Vector::new(0.0, 3.0), blur_radius: 8.0 }
        } else {
            Shadow { color: Color { a: 0.28, ..BLACK }, offset: Vector::new(0.0, 2.0), blur_radius: 5.0 }
        };
        style
    }
}

/// Wraps a button style function for cosmic's theme.
pub fn button_class(f: impl Fn(&cosmic::Theme, button::Status) -> button::Style + 'static) -> cosmic::theme::iced::Button {
    cosmic::theme::iced::Button::Custom(Box::new(f))
}

/// Cubic-bezier(0.23, 1, 0.32, 1): the extension's exact ease-out curve.
pub fn ease_out(t: f32) -> f32 {
    bezier(0.23, 1.0, 0.32, 1.0, t)
}

pub fn ease_out_back(t: f32) -> f32 {
    let (c1, c3) = (1.70158f32, 2.70158f32);
    let t = t.clamp(0.0, 1.0) - 1.0;
    1.0 + c3 * t * t * t + c1 * t * t
}

pub fn ease_in_out_sine(t: f32) -> f32 {
    -((std::f32::consts::PI * t.clamp(0.0, 1.0)).cos() - 1.0) / 2.0
}

fn bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let curve = |a: f32, b: f32, s: f32| 3.0 * a * s * (1.0 - s).powi(2) + 3.0 * b * s * s * (1.0 - s) + s.powi(3);
    // Solve x(s) = t by bisection; 24 steps is far below a pixel.
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        if curve(x1, x2, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    curve(y1, y2, (lo + hi) / 2.0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn curves() {
        assert!((super::ease_out(0.0)).abs() < 1e-3);
        assert!((super::ease_out(1.0) - 1.0).abs() < 1e-3);
        assert!(super::ease_out(0.3) > 0.7, "steep start");
        assert!(super::ease_out_back(0.6) > 1.0, "overshoots");
    }
}
