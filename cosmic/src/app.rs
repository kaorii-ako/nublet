//! The applet: the pill in the panel and the island under it. Port of `island.js` plus the
//! tab views. The island's states, springs, priorities and timings follow the extension; see
//! README for the few places COSMIC works differently.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use cosmic::app::{Core, Task};
use cosmic::iced::font::Weight;
use cosmic::iced::widget::{button, canvas, column, container, mouse_area, pin, row, scrollable, sensor, stack, text, Space};
use cosmic::iced::{alignment, keyboard, window, Alignment, Color, Length, Limits, Padding, Rectangle, Size, Subscription};
use cosmic::surface::action::{app_popup, destroy_popup};
use cosmic::{Application, Element, Theme};
use tokio::sync::mpsc::UnboundedSender;

use crate::activities::{self, Activity, Art};
use crate::calendar;
use crate::cassette::{self, Cassette};
use crate::claude::{self, Session, State as ClaudeState};
use crate::clipboard;
use crate::config::{Config, PRESETS, WIDGETS};
use crate::draw::{text_width, Bars, Edge, Pill, BARS_WIDTH, EAR};
use crate::feed::{self, Item};
use crate::hook_install;
use crate::media::{self, Player};
use crate::parse::{cpu_percent, format_gib, format_rate, line_index_at, LyricLine};
use crate::reveal::reveal;
use crate::spring::{self, Params, Spring};
use crate::stats::{self, Sample, Sensors};
use crate::style::{self, white, Action as Act, DIM, SMALL, TEXT, WHITE};
use crate::system;
use crate::weather::{self, Report};

const APP_ID: &str = "dev.kaorii.CosmicAppletNublet";

const PAD: f32 = 18.0;
const HOVER_GROW: (f32, f32) = (16.0, 6.0);
const OPEN_WIDTH: f32 = 600.0;
const OPEN_MIN_HEIGHT: f32 = 90.0;
const OPEN_MAX_HEIGHT: f32 = 400.0;
const OPEN_RADIUS: f32 = 32.0;
const HEADER_HEIGHT: f32 = 28.0;
const CONTENT_SPACING: f32 = 10.0;
const PRESS_SCALE: f32 = 0.97;
const BUMP_KICK: f32 = 1.5;
const LEVEL_WIDTH: f32 = 72.0;
const COMPACT_SPACING: f32 = 6.0;
const INNER_WIDTH: f32 = OPEN_WIDTH - 2.0 * PAD;

const DONE_VISIBLE: f64 = 8.0;
const VOLUME_SECONDS: u64 = 1500;
const HEADPHONES_SECONDS: u64 = 4000;
const TIMER_DONE_SECONDS: u64 = 10;
const FEED_NEW_SECONDS: u64 = 6;
const FEED_POLL: Duration = Duration::from_secs(300);
const TIMER_PRESETS: [u64; 5] = [1, 5, 15, 25, 45];

fn press() -> Params {
    spring::params(0.14, 1.0)
}
fn bump() -> Params {
    spring::params(0.32, 0.55)
}

fn view_info(id: &str) -> (&'static str, &'static str) {
    match id {
        "claude" => ("Claude", "utilities-terminal-symbolic"),
        "stats" => ("Stats", "power-profile-performance-symbolic"),
        "timer" => ("Timer", "alarm-symbolic"),
        "clipboard" => ("Clipboard", "edit-paste-symbolic"),
        "media" => ("Media", "audio-x-generic-symbolic"),
        "weather" => ("Weather", "weather-few-clouds-symbolic"),
        "calendar" => ("Calendar", "x-office-calendar-symbolic"),
        "gmail" => ("Gmail", "mail-unread-symbolic"),
        "github" => ("GitHub", "folder-remote-symbolic"),
        _ => ("", "image-missing-symbolic"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ui {
    Collapsed,
    Hover,
    Open,
}

#[derive(Clone, Copy)]
struct Motion {
    open: Params,
    hover: Params,
    close: Params,
}

/// width, height, radius
#[derive(Clone, Copy)]
struct Geometry([Spring; 3]);

impl Geometry {
    fn new(w: f32, h: f32, r: f32) -> Self {
        Self([Spring::new(w), Spring::new(h), Spring::new(r)])
    }
    fn target(&mut self, w: f32, h: f32, r: f32) {
        self.0[0].target = w;
        self.0[1].target = h;
        self.0[2].target = r;
    }
    fn step(&mut self, dt: f32, p: Params) {
        self.0.iter_mut().for_each(|s| s.step(dt, p));
    }
    fn settled(&self) -> bool {
        self.0.iter().all(Spring::settled)
    }
    fn snap(&mut self) {
        self.0.iter_mut().for_each(Spring::snap);
    }
    fn w(&self) -> f32 {
        self.0[0].value.round().max(1.0)
    }
    fn h(&self) -> f32 {
        self.0[1].value.round().max(1.0)
    }
    fn r(&self) -> f32 {
        self.0[2].value.round().max(0.0)
    }
}

#[derive(Default)]
struct Timer {
    duration: Duration,
    remaining: Duration,
    ends_at: Option<Instant>,
    done_at: Option<Instant>,
}

impl Timer {
    fn left(&self) -> Duration {
        match self.ends_at {
            Some(end) => end.saturating_duration_since(Instant::now()),
            None => self.remaining,
        }
    }
}

fn format_timer(left: Duration) -> String {
    let total = (left.as_millis() as u64).div_ceil(1000);
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[derive(Default)]
struct FeedState {
    items: Vec<Item>,
    message: Option<String>,
    known: Option<Vec<String>>,
    loading: bool,
}

#[derive(Default, Clone)]
struct StatsText {
    cpu: String,
    cpu_temp: String,
    gpu: String,
    gpu_temp: String,
    ram: String,
    ram_total: String,
    nvme: String,
    down: String,
    up: String,
}

#[derive(Clone, Default)]
struct SettingsForm {
    font: String,
    player: String,
    gpu: String,
    city: String,
    feeds: String,
    address: String,
    password: String,
    password_saved: bool,
    note: Option<String>,
}

#[derive(Clone, Debug)]
pub enum Message {
    Noop,
    Tick,
    Frame(Instant),
    PopupClosed(window::Id),
    PillEnter,
    PillExit,
    PillPress,
    PillRelease,
    Close,
    DestroyPopup,
    Key(keyboard::Event),
    Preset(&'static str),
    Tab(&'static str),
    Gear,
    ViewSize(Size),
    Claude(HashMap<String, Session>),
    ClaudeAnswer(String, &'static str),
    ClaudeFocus(String),
    System(system::Event),
    Media(media::Event),
    MediaControl(&'static str),
    MediaSeek(f32),
    Art(String, Option<cosmic::iced::widget::image::Handle>),
    Lyrics(String, Option<Vec<LyricLine>>),
    StatsTick,
    Stats(Box<(Sensors, Sample)>),
    TimerSet(u64),
    TimerAdd(u64),
    TimerToggle,
    TimerReset,
    Clip(clipboard::Event),
    ClipCopy(usize),
    ClipClear,
    Weather(Result<Report, String>),
    Calendar(Result<Vec<calendar::Event>, String>),
    FeedPoll,
    Feed(&'static str, feed::Outcome),
    Open(String),
    Form(FormField, String),
    FormSubmit,
    PasswordSaved(Result<bool, String>),
    PasswordKnown(bool),
    Motion(&'static str, i32),
    Lyrics2(bool),
    Fahrenheit(bool),
    WidgetToggle(&'static str, &'static str, bool),
    HookToggle,
}

#[derive(Clone, Copy, Debug)]
pub enum FormField {
    Font,
    Player,
    Gpu,
    City,
    Feeds,
    Address,
    Password,
}

pub struct Nublet {
    core: Core,
    config: Config,
    popup: Option<window::Id>,
    popup_closed_at: Option<Instant>,
    ui: Ui,
    hovered: bool,
    pressed: bool,
    closing: bool,
    pill: Geometry,
    island: Geometry,
    scale: Spring,
    scale_params: Params,
    geometry_params: Params,
    motion: Motion,
    last_frame: Option<Instant>,
    epoch: Instant,

    activities: HashMap<&'static str, Activity>,
    compact_key: Option<String>,
    compact_text: String,
    ghost: Option<(String, Instant)>,
    label_in: Option<Instant>,
    icon_pop: Option<Instant>,
    mic: bool,
    camera: bool,
    collapsed_width: f32,
    scheduled: Vec<Instant>,

    tab: Option<&'static str>,
    tab_switch: Option<(Instant, f32)>,
    revealed_at: Option<Instant>,
    hidden_at: Option<Instant>,
    view_height: f32,
    settings: Option<SettingsForm>,

    sessions: HashMap<String, Session>,
    claude_pop: HashMap<String, Instant>,
    claude_rows: HashMap<String, Instant>,

    media_tx: Option<UnboundedSender<media::Command>>,
    players: HashMap<String, Player>,
    art: Art,
    art_url: Option<String>,
    lyrics: Option<Vec<LyricLine>>,
    lyrics_url: Option<String>,

    sensors: Option<Sensors>,
    stats_prev: Option<Sample>,
    stats: StatsText,

    timer: Timer,
    clips: Vec<String>,
    clip_error: Option<String>,
    weather: Option<Result<Report, String>>,
    weather_at: Option<Instant>,
    calendar: Option<Result<Vec<calendar::Event>, String>>,
    calendar_at: Option<Instant>,
    feeds: HashMap<&'static str, FeedState>,
    hook: (bool, String),
}

fn motion(config: &Config) -> Motion {
    let speed = config.motion_speed as f32 / 100.0;
    let bounce = config.motion_bounce as f32 / 100.0;
    Motion {
        open: spring::params(0.32 / speed, 1.0 - bounce),
        hover: spring::params(0.25 / speed, 1.0),
        close: spring::params(0.28 / speed, 1.0),
    }
}

fn since(at: Option<Instant>, now: Instant) -> Option<f32> {
    at.map(|a| now.saturating_duration_since(a).as_secs_f32() * 1000.0)
}

/// Eased 0..1 progress of an animation `duration` ms long that began `delay` ms after `at`.
fn progress(at: Option<Instant>, now: Instant, delay: f32, duration: f32) -> f32 {
    match since(at, now) {
        Some(ms) => style::ease_out(((ms - delay) / duration).clamp(0.0, 1.0)),
        None => 1.0,
    }
}

fn clock_text() -> String {
    let lang = std::env::var("LC_TIME").or_else(|_| std::env::var("LANG")).unwrap_or_default();
    let twelve = ["en_US", "en_CA", "en_AU", "en_PH", "en_IN"].iter().any(|l| lang.starts_with(l));
    let now = chrono::Local::now();
    if twelve {
        now.format("%b %-d  %-I:%M %p").to_string()
    } else {
        now.format("%b %-d  %H:%M").to_string()
    }
}

fn icon<'a>(name: &str, size: u16, color: Color) -> Element<'a, Message> {
    cosmic::widget::icon(cosmic::widget::icon::from_name(name.to_string()).symbolic(true).size(size).handle())
        .size(size)
        .class(cosmic::theme::Svg::Custom(Rc::new(move |_| cosmic::iced::widget::svg::Style { color: Some(color) })))
        .into()
}

fn label<'a>(content: impl Into<String>, size: f32, font: cosmic::iced::Font, color: Color) -> cosmic::iced::widget::Text<'a, Theme> {
    text(content.into()).size(size).font(font).class(color)
}

fn one_line<'a>(content: impl Into<String>, size: f32, font: cosmic::iced::Font, color: Color) -> cosmic::iced::widget::Text<'a, Theme> {
    label(content, size, font, color)
        .wrapping(cosmic::iced::widget::text::Wrapping::None)
        .ellipsize(cosmic::iced::advanced::text::Ellipsize::End(cosmic::iced::advanced::text::EllipsizeHeightLimit::Lines(1)))
}

fn dim<'a>(content: impl Into<String>) -> cosmic::iced::widget::Text<'a, Theme> {
    label(content, TEXT, style::medium(), DIM)
}

fn empty<'a>(content: impl Into<String>) -> Element<'a, Message> {
    container(label(content, TEXT, style::medium(), white(0.5))).padding(12).into()
}

fn action<'a>(content: impl Into<String>, kind: Act, message: Message) -> Element<'a, Message> {
    button(label(content, TEXT, style::semibold(), WHITE))
        .padding(Padding { top: 5.0, bottom: 5.0, left: 13.0, right: 13.0 })
        .class(style::button_class(style::action(kind)))
        .on_press(message)
        .into()
}

fn card<'a>(content: impl Into<Element<'a, Message>>) -> container::Container<'a, Message, Theme, cosmic::Renderer> {
    container(content).padding([10, 12]).width(Length::Fill).style(style::card)
}

fn sleep_until(at: Instant) -> Task<Message> {
    Task::perform(tokio::time::sleep_until(tokio::time::Instant::from_std(at)), |_| cosmic::Action::App(Message::Tick))
}

impl Nublet {
    fn panel_height(&self) -> f32 {
        let (_, h) = self.core.applet.suggested_size(true);
        let (_, pad) = self.core.applet.suggested_padding(true);
        (h + 2 * pad) as f32
    }

    fn edge(&self) -> Edge {
        use cosmic::applet::cosmic_panel_config::PanelAnchor;
        match self.core.applet.anchor {
            PanelAnchor::Top => Edge::Top,
            PanelAnchor::Bottom => Edge::Bottom,
            _ => Edge::None,
        }
    }

    fn widgets(&self) -> Vec<&'static str> {
        self.config.preset_widgets()
    }

    fn has(&self, id: &str) -> bool {
        self.widgets().contains(&id)
    }

    fn view_active(&self, id: &str) -> bool {
        self.ui == Ui::Open && self.settings.is_none() && self.tab == Some(id)
    }

    fn set_activity(&mut self, id: &'static str, activity: Option<Activity>) {
        match activity {
            Some(a) => {
                self.activities.insert(id, a);
            }
            None => {
                self.activities.remove(id);
            }
        }
    }

    fn chosen(&self) -> Option<&Player> {
        media::choose(&self.players, &self.config.preferred_player)
    }

    // ---------- geometry ----------

    fn pill_target(&self) -> (f32, f32, f32) {
        let h = self.panel_height();
        if self.ui == Ui::Collapsed {
            let band = (h - HOVER_GROW.1).max(16.0);
            (self.collapsed_width, band, band / 2.0)
        } else {
            (self.collapsed_width + HOVER_GROW.0, h, h / 2.0)
        }
    }

    fn open_height(&self) -> f32 {
        (PAD + HEADER_HEIGHT + CONTENT_SPACING + self.view_height + PAD).ceil().clamp(OPEN_MIN_HEIGHT, OPEN_MAX_HEIGHT)
    }

    fn retarget(&mut self) {
        let (w, h, r) = self.pill_target();
        self.pill.target(w, h, r);
        if self.ui == Ui::Open {
            self.island.target(OPEN_WIDTH, self.open_height(), OPEN_RADIUS);
        } else {
            self.island.target(w, h, r);
        }
        self.geometry_params = match self.ui {
            Ui::Open => self.motion.open,
            Ui::Hover => self.motion.hover,
            Ui::Collapsed => self.motion.close,
        };
    }

    fn set_ui(&mut self, ui: Ui) {
        let was_open = self.ui == Ui::Open;
        self.ui = ui;
        let now = Instant::now();
        if ui == Ui::Open && !was_open {
            // Open on whatever the pill was showing, like the extension.
            if let Some(top) = activities::pick(&self.activities, now) {
                if self.has(top.id) && self.tab != Some(top.id) {
                    self.tab = Some(top.id);
                }
            }
            self.revealed_at = Some(now);
            self.hidden_at = None;
            self.tab_switch = None;
        } else if ui != Ui::Open && was_open {
            self.hidden_at = Some(now);
        }
        self.retarget();
    }

    fn animating(&self, now: Instant) -> bool {
        let busy = |at: Option<Instant>, ms: f32| since(at, now).is_some_and(|t| t < ms);
        !self.pill.settled()
            || (self.popup.is_some() && !self.island.settled())
            || !self.scale.settled()
            || busy(self.label_in, 230.0)
            || self.ghost.as_ref().is_some_and(|(_, at)| busy(Some(*at), 90.0))
            || busy(self.icon_pop, 320.0)
            || (self.popup.is_some()
                && (busy(self.revealed_at, 260.0)
                    || busy(self.hidden_at, 90.0)
                    || self.tab_switch.is_some_and(|(at, _)| busy(Some(at), 180.0))
                    || self.claude_rows.values().any(|at| busy(Some(*at), 320.0))
                    || self.claude_pop.values().any(|at| busy(Some(*at), 320.0))))
            || self.activities_top().is_some_and(|a| a.bars)
            || (self.view_active("media") && self.chosen().is_some_and(Player::playing))
            || (self.closing && self.popup.is_some())
    }

    fn activities_top(&self) -> Option<&Activity> {
        activities::pick(&self.activities, Instant::now())
    }

    fn frame(&mut self, now: Instant) -> Task<Message> {
        let dt = self.last_frame.map(|t| now.saturating_duration_since(t).as_secs_f32()).unwrap_or(1.0 / 60.0);
        self.last_frame = Some(now);
        self.pill.step(dt, self.geometry_params);
        self.island.step(dt, self.geometry_params);
        self.scale.step(dt, self.scale_params);
        if self.pill.settled() {
            self.pill.snap();
        }
        if self.island.settled() {
            self.island.snap();
        }
        if self.scale.settled() {
            self.scale.snap();
        }
        if self.closing && self.island.settled() && since(self.hidden_at, now).is_none_or(|t| t >= 90.0) {
            return self.update(Message::DestroyPopup);
        }
        Task::none()
    }

    // ---------- activities ----------

    fn visible_sessions(&self) -> Vec<&Session> {
        let now = chrono::Utc::now().timestamp_millis() as f64 / 1000.0;
        let mut active: Vec<&Session> = self
            .sessions
            .values()
            .filter(|s| s.state != ClaudeState::Idle && !(s.state == ClaudeState::Done && now - s.updated > DONE_VISIBLE))
            .collect();
        active.sort_by(|a, b| a.state.urgency().cmp(&b.state.urgency()).then(b.updated.total_cmp(&a.updated)));
        active
    }

    fn sync_claude(&mut self) -> Option<Instant> {
        if !self.has("claude") {
            self.set_activity("claude", None);
            return None;
        }
        let active = self.visible_sessions();
        let activity = active.first().map(|top| {
            let (priority, icon, color) = state_look(top.state);
            let name = if top.tile_title.is_empty() { top.project.clone() } else { top.tile_title.clone() };
            let what = match top.state {
                ClaudeState::Permission => Some(if top.tool.is_empty() { "needs approval".to_string() } else { top.tool.clone() }),
                ClaudeState::Error => Some("failed".into()),
                ClaudeState::Done => Some("done".into()),
                _ => None,
            };
            Activity {
                icon: Some(icon),
                icon_color: Some(color),
                icon_small: matches!(top.state, ClaudeState::Idle | ClaudeState::Working | ClaudeState::Terminal),
                text: what.map(|w| format!("{name} · {w}")),
                key: format!("{}:{:?}:{}", top.id, top.state, top.request.clone().unwrap_or_default()),
                badge: (active.len() > 1).then(|| format!("+{}", active.len() - 1)),
                bump: top.state == ClaudeState::Permission,
                pop: top.state == ClaudeState::Done,
                ..Activity::new("claude", priority)
            }
        });
        self.set_activity("claude", activity);
        // Done sessions leave the pill after a while; wake up then.
        let now = chrono::Utc::now().timestamp_millis() as f64 / 1000.0;
        self.sessions
            .values()
            .filter(|s| s.state == ClaudeState::Done && now - s.updated <= DONE_VISIBLE)
            .map(|s| s.updated + DONE_VISIBLE - now)
            .fold(None, |min: Option<f64>, left| Some(min.map_or(left, |m| m.min(left))))
            .map(|left| Instant::now() + Duration::from_secs_f64(left.max(0.0) + 0.05))
    }

    fn current_lyric(&self) -> (Option<String>, Option<Instant>) {
        let (Some(lines), Some(player)) = (&self.lyrics, self.chosen()) else { return (None, None) };
        let now = player.now();
        let index = line_index_at(lines, now);
        let text = index.and_then(|i| (!lines[i].text.is_empty()).then(|| lines[i].text.clone()));
        let next = if player.playing() {
            let next = lines.get(index.map_or(0, |i| i + 1));
            next.map(|n| Instant::now() + Duration::from_secs_f64(((n.time - now) / player.rate.max(0.01)).max(0.05)))
        } else {
            None
        };
        (text, next)
    }

    fn sync_media(&mut self) -> (Option<Instant>, Task<Message>) {
        let mut tasks = Vec::new();
        let (url, lyrics_url) = match self.chosen() {
            Some(p) if self.has("media") => (p.art_url.clone(), if self.config.lyrics { p.url.clone() } else { None }),
            _ => (None, None),
        };
        if url != self.art_url {
            self.art_url = url.clone();
            self.art = Art::Placeholder;
            if let Some(url) = url {
                tasks.push(Task::perform(media::load_art(url.clone()), move |h| cosmic::Action::App(Message::Art(url.clone(), h))));
            }
        }
        if lyrics_url != self.lyrics_url {
            self.lyrics_url = lyrics_url.clone();
            self.lyrics = None;
            if let Some(url) = lyrics_url.filter(|u| u.starts_with("file://")) {
                tasks.push(Task::perform(media::load_lyrics(url.clone()), move |l| cosmic::Action::App(Message::Lyrics(url.clone(), l))));
            }
        }
        let (line, next) = self.current_lyric();
        let activity = match self.chosen() {
            Some(p) if p.playing() && self.has("media") => {
                let title = if p.title.is_empty() { "Playing".to_string() } else { p.title.clone() };
                Some(Activity {
                    art: Some(self.art.clone()),
                    key: format!("{}:{}", p.track_id.clone().unwrap_or_else(|| title.clone()), line.clone().unwrap_or_default()),
                    text: Some(line.unwrap_or(title)),
                    bars: true,
                    ..Activity::new("media", 30)
                })
            }
            _ => None,
        };
        self.set_activity("media", activity);
        (next, Task::batch(tasks))
    }

    fn sync_timer(&mut self) {
        if !self.has("timer") {
            self.set_activity("timer", None);
            return;
        }
        if let Some(_end) = self.timer.ends_at {
            if self.timer.left().is_zero() {
                self.timer.ends_at = None;
                self.timer.remaining = Duration::ZERO;
                self.timer.done_at = Some(Instant::now());
                play_sound();
                self.set_activity(
                    "timer",
                    Some(Activity {
                        icon: Some("alarm-symbolic"),
                        icon_color: Some(style::STATE_DONE),
                        text: Some("Timer done".into()),
                        key: "done".into(),
                        pop: true,
                        until: Some(Instant::now() + Duration::from_secs(TIMER_DONE_SECONDS)),
                        ..Activity::new("timer", 85)
                    }),
                );
            } else {
                self.set_activity(
                    "timer",
                    Some(Activity {
                        icon: Some("alarm-symbolic"),
                        text: Some(format_timer(self.timer.left())),
                        key: "running".into(),
                        ..Activity::new("timer", 40)
                    }),
                );
            }
        } else if !self.timer.remaining.is_zero() {
            self.set_activity("timer", None);
        }
    }

    /// Recomputes what the pill shows and schedules the next wake-up. Runs after every message.
    fn sync(&mut self) -> Task<Message> {
        let mut wakeups = Vec::new();
        wakeups.extend(self.sync_claude());
        let (lyric_next, media_task) = self.sync_media();
        wakeups.extend(lyric_next);
        self.sync_timer();
        for id in ["volume", "headphones"] {
            if self.activities.get(id).is_some_and(|a| a.until.is_some_and(|u| u <= Instant::now())) {
                self.activities.remove(id);
            }
        }

        let now = Instant::now();
        let activity = activities::pick(&self.activities, now).cloned();
        let previous = std::mem::take(&mut self.compact_text);
        self.compact_text = activity.as_ref().and_then(|a| a.text.clone()).unwrap_or_else(clock_text);
        let key = match &activity {
            Some(a) if a.text.is_some() => format!("{}:{}", a.id, a.key),
            _ => "clock".to_string(),
        };
        if self.compact_key.as_ref().is_some_and(|k| *k != key) {
            if previous != self.compact_text {
                self.ghost = Some((previous, now));
                self.label_in = Some(now);
            }
            if let Some(a) = &activity {
                if a.bump {
                    self.scale.velocity += BUMP_KICK;
                    self.scale_params = bump();
                    self.last_frame = None;
                }
                if a.pop {
                    self.icon_pop = Some(now);
                }
            }
        }
        self.compact_key = Some(key);
        self.collapsed_width = (self.compact_width(activity.as_ref()) + 2.0 * PAD).ceil();
        self.retarget();

        wakeups.extend(activities::next_expiry(&self.activities, now).map(|t| t + Duration::from_millis(20)));
        let next_minute = {
            let secs = chrono::Local::now().timestamp() % 60;
            now + Duration::from_secs((60 - secs) as u64) + Duration::from_millis(30)
        };
        wakeups.push(next_minute);

        let mut tasks = vec![media_task];
        self.scheduled.retain(|t| *t > now);
        for at in wakeups {
            if !self.scheduled.iter().any(|s| s.saturating_duration_since(at).max(at.saturating_duration_since(*s)) < Duration::from_millis(15)) {
                self.scheduled.push(at);
                tasks.push(sleep_until(at));
            }
        }
        Task::batch(tasks)
    }

    fn compact_width(&self, activity: Option<&Activity>) -> f32 {
        let mut widths = Vec::new();
        if activity.is_some_and(|a| a.art.is_some()) {
            widths.push(18.0);
        } else if let Some(a) = activity.filter(|a| a.icon.is_some()) {
            widths.push(if a.icon_small { 8.0 } else { 14.0 });
        }
        widths.push(text_width(&self.compact_text, TEXT, style::semibold()));
        if activity.is_some_and(|a| a.level.is_some()) {
            widths.push(LEVEL_WIDTH);
        }
        if let Some(badge) = activity.and_then(|a| a.badge.as_ref()) {
            widths.push(text_width(badge, SMALL, style::semibold()));
        }
        if activity.is_some_and(|a| a.bars) {
            widths.push(BARS_WIDTH);
        }
        widths.extend([self.mic, self.camera].iter().filter(|on| **on).map(|_| 6.0));
        widths.iter().sum::<f32>() + COMPACT_SPACING * (widths.len().saturating_sub(1)) as f32
    }

    // ---------- open and close ----------

    fn open(&mut self) -> Task<Message> {
        if self.popup.is_some() {
            if self.closing {
                self.closing = false;
                self.set_ui(Ui::Open);
                self.last_frame = None;
            }
            return Task::none();
        }
        let Some(parent) = self.core.main_window_id() else { return Task::none() };
        let id = window::Id::unique();
        self.popup = Some(id);
        self.closing = false;
        // The island grows out of the pill.
        let (w, h, r) = (self.pill.w(), self.pill.h(), self.pill.r());
        self.island = Geometry::new(w, h, r);
        self.set_ui(Ui::Open);
        self.last_frame = None;
        let mut tasks = vec![self.on_view_shown()];

        let mut settings = self.core.applet.get_popup_settings(parent, id, Some((OPEN_WIDTH as u32, OPEN_MAX_HEIGHT as u32)), None, None);
        settings.positioner.size_limits = Limits::NONE
            .min_width(OPEN_WIDTH)
            .max_width(OPEN_WIDTH)
            .min_height(OPEN_MAX_HEIGHT)
            .max_height(OPEN_MAX_HEIGHT);
        settings.positioner.offset = (0, 0);
        settings.positioner.anchor_rect = Rectangle {
            x: 0,
            y: 0,
            width: (w + 2.0 * EAR).ceil() as i32,
            height: self.panel_height() as i32,
        };
        let action = app_popup::<Nublet>(
            |_| cosmic::surface::action::LiveSettings { blur: Some(false), ..Default::default() },
            move |_| settings.clone(),
            None,
        );
        tasks.push(cosmic::task::message(cosmic::Action::Surface(action)));
        Task::batch(tasks)
    }

    fn close(&mut self) -> Task<Message> {
        if self.popup.is_none() || self.closing {
            return Task::none();
        }
        self.leave_settings();
        self.closing = true;
        self.set_ui(if self.hovered { Ui::Hover } else { Ui::Collapsed });
        self.last_frame = None;
        Task::none()
    }

    /// Work a tab does when it comes into view, like the extension's setActive(true).
    fn on_view_shown(&mut self) -> Task<Message> {
        let Some(tab) = self.tab else { return Task::none() };
        if self.settings.is_some() {
            return Task::none();
        }
        let now = Instant::now();
        let fresh = |at: Option<Instant>, secs: u64| at.is_some_and(|t| now.duration_since(t) < Duration::from_secs(secs));
        match tab {
            "claude" => {
                self.claude_rows.clear();
                Task::none()
            }
            "stats" => self.update(Message::StatsTick),
            "media" => {
                if let (Some(tx), Some(p)) = (&self.media_tx, self.chosen()) {
                    let _ = tx.send(media::Command::RefreshPosition(p.name.clone()));
                }
                Task::none()
            }
            "weather" if !fresh(self.weather_at, 600) => self.fetch_weather(),
            "calendar" if !fresh(self.calendar_at, 120) => self.fetch_calendar(),
            "gmail" | "github" => self.fetch_feed(tab),
            _ => Task::none(),
        }
    }

    fn fetch_weather(&mut self) -> Task<Message> {
        let city = self.config.weather_city.trim().to_string();
        if city.is_empty() {
            self.weather = None;
            return Task::none();
        }
        self.weather_at = Some(Instant::now());
        Task::perform(weather::fetch(city, self.config.fahrenheit), |r| cosmic::Action::App(Message::Weather(r)))
    }

    fn fetch_calendar(&mut self) -> Task<Message> {
        if self.config.calendar_feeds.is_empty() {
            self.calendar = None;
            return Task::none();
        }
        self.calendar_at = Some(Instant::now());
        let begin = chrono::Local::now().date_naive().and_time(chrono::NaiveTime::MIN);
        let from = chrono::TimeZone::from_local_datetime(&chrono::Local, &begin).earliest().unwrap_or_else(chrono::Local::now);
        let to = from + chrono::Duration::days(2);
        Task::perform(calendar::fetch(self.config.calendar_feeds.clone(), from, to), |r| cosmic::Action::App(Message::Calendar(r)))
    }

    fn fetch_feed(&mut self, id: &'static str) -> Task<Message> {
        let state = self.feeds.entry(id).or_default();
        if state.loading {
            return Task::none();
        }
        state.loading = true;
        if state.message.is_none() && state.items.is_empty() && state.known.is_none() {
            state.message = Some("Loading…".into());
        }
        if id == "gmail" {
            Task::perform(feed::gmail(self.config.gmail_address.clone()), |r| cosmic::Action::App(Message::Feed("gmail", r)))
        } else {
            Task::perform(feed::github(), |r| cosmic::Action::App(Message::Feed("github", r)))
        }
    }

    fn leave_settings(&mut self) {
        if let Some(form) = self.settings.take() {
            self.apply_form(&form);
        }
    }

    fn apply_form(&mut self, form: &SettingsForm) {
        let mut next = self.config.clone();
        next.font_family = form.font.trim().to_string();
        next.preferred_player = form.player.trim().to_string();
        next.gpu_pci = form.gpu.trim().to_string();
        next.weather_city = form.city.trim().to_string();
        next.calendar_feeds = form.feeds.split([',', '\n', ' ']).map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect();
        next.gmail_address = form.address.trim().to_string();
        self.set_config(next);
    }

    fn set_config(&mut self, next: Config) {
        if next == self.config {
            return;
        }
        let city_changed = next.weather_city != self.config.weather_city || next.fahrenheit != self.config.fahrenheit;
        let feeds_changed = next.calendar_feeds != self.config.calendar_feeds;
        if next.gpu_pci != self.config.gpu_pci {
            self.sensors = None;
        }
        if next.font_family != self.config.font_family {
            style::set_family(&next.font_family);
        }
        if next.gmail_address != self.config.gmail_address {
            self.feeds.remove("gmail");
        }
        self.config = next;
        self.config.save();
        self.motion = motion(&self.config);
        if city_changed {
            self.weather = None;
            self.weather_at = None;
        }
        if feeds_changed {
            self.calendar = None;
            self.calendar_at = None;
        }
        self.sync_views();
    }

    /// Drops state of tabs that left the preset and picks a valid tab, like `_syncViews`.
    fn sync_views(&mut self) {
        let wanted = self.widgets();
        for id in ["claude", "media", "timer", "gmail", "github"] {
            if !wanted.contains(&id) {
                self.activities.remove(id);
            }
        }
        if !wanted.contains(&"timer") {
            self.timer = Timer { duration: Duration::from_secs(25 * 60), remaining: Duration::from_secs(25 * 60), ..Timer::default() };
        }
        if !wanted.contains(&"clipboard") {
            self.clips.clear();
        }
        self.feeds.retain(|id, _| wanted.contains(id));
        if !self.tab.is_some_and(|t| wanted.contains(&t)) {
            self.tab = wanted.first().copied();
        }
        self.retarget();
    }
}

fn state_look(state: ClaudeState) -> (i32, &'static str, Color) {
    match state {
        ClaudeState::Permission => (100, "security-high-symbolic", style::STATE_PERMISSION),
        ClaudeState::Error => (90, "dialog-error-symbolic", style::STATE_ERROR),
        ClaudeState::Done => (50, "object-select-symbolic", style::STATE_DONE),
        ClaudeState::Terminal => (45, "media-record-symbolic", style::STATE_PERMISSION),
        ClaudeState::Working => (10, "media-record-symbolic", style::STATE_IDLE),
        ClaudeState::Idle => (0, "media-record-symbolic", style::STATE_IDLE),
    }
}

fn status_text(s: &Session) -> String {
    match s.state {
        ClaudeState::Working => "Working".into(),
        ClaudeState::Permission => "Needs approval".into(),
        ClaudeState::Terminal => "Waiting in terminal".into(),
        ClaudeState::Done if !s.detail.is_empty() => s.detail.clone(),
        ClaudeState::Done => "Done".into(),
        ClaudeState::Error => "Stopped with an error".into(),
        ClaudeState::Idle => "Idle".into(),
    }
}

fn play_sound() {
    let attempts: [&[&str]; 3] = [
        &["canberra-gtk-play", "-i", "complete", "-d", "Timer done"],
        &["pw-play", "/usr/share/sounds/freedesktop/stereo/complete.oga"],
        &["paplay", "/usr/share/sounds/freedesktop/stereo/complete.oga"],
    ];
    std::thread::spawn(move || {
        for argv in attempts {
            let ok = std::process::Command::new(argv[0])
            .env_remove("WAYLAND_SOCKET")
            .env_remove("X_PRIVILEGED_WAYLAND_SOCKET")
                .args(&argv[1..])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if ok {
                break;
            }
        }
    });
}

impl cosmic::Application for Nublet {
    type Executor = cosmic::executor::Default;
    type Flags = ();
    type Message = Message;
    const APP_ID: &'static str = APP_ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(core: Core, _: ()) -> (Self, Task<Message>) {
        let config = Config::load();
        style::set_family(&config.font_family);
        crate::focus::start();
        let minutes = Duration::from_secs(25 * 60);
        let mut app = Nublet {
            core,
            motion: motion(&config),
            config,
            popup: None,
            popup_closed_at: None,
            ui: Ui::Collapsed,
            hovered: false,
            pressed: false,
            closing: false,
            pill: Geometry::new(120.0, 26.0, 13.0),
            island: Geometry::new(120.0, 26.0, 13.0),
            scale: Spring::with_precision(1.0, 0.0005),
            scale_params: press(),
            geometry_params: spring::params(0.28, 1.0),
            last_frame: None,
            epoch: Instant::now(),
            activities: HashMap::new(),
            compact_key: None,
            compact_text: String::new(),
            ghost: None,
            label_in: None,
            icon_pop: None,
            mic: false,
            camera: false,
            collapsed_width: 0.0,
            scheduled: Vec::new(),
            tab: None,
            tab_switch: None,
            revealed_at: None,
            hidden_at: None,
            view_height: 0.0,
            settings: None,
            sessions: HashMap::new(),
            claude_pop: HashMap::new(),
            claude_rows: HashMap::new(),
            media_tx: None,
            players: HashMap::new(),
            art: Art::Placeholder,
            art_url: None,
            lyrics: None,
            lyrics_url: None,
            sensors: None,
            stats_prev: None,
            stats: StatsText::default(),
            timer: Timer { duration: minutes, remaining: minutes, ..Timer::default() },
            clips: Vec::new(),
            clip_error: None,
            weather: None,
            weather_at: None,
            calendar: None,
            calendar_at: None,
            feeds: HashMap::new(),
            hook: hook_install::status(),
        };
        app.sync_views();
        let task = app.sync();
        // First layout: no animation from the placeholder size.
        app.pill.snap();
        app.island.snap();
        let wanted: Vec<&'static str> = ["gmail", "github"].into_iter().filter(|id| app.has(id)).collect();
        let feeds: Vec<Task<Message>> = wanted.into_iter().map(|id| app.fetch_feed(id)).collect();
        (app, Task::batch([task, Task::batch(feeds)]))
    }

    fn on_close_requested(&self, id: window::Id) -> Option<Message> {
        Some(Message::PopupClosed(id))
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![Subscription::run(system::watch).map(Message::System)];
        if self.has("claude") {
            subs.push(Subscription::run(claude::watch).map(Message::Claude));
        }
        if self.has("media") {
            subs.push(Subscription::run(media::watch).map(Message::Media));
        }
        if self.has("clipboard") {
            subs.push(Subscription::run(clipboard::watch).map(Message::Clip));
        }
        if self.has("gmail") || self.has("github") {
            subs.push(cosmic::iced::time::every(FEED_POLL).map(|_| Message::FeedPoll));
        }
        if self.view_active("stats") {
            subs.push(cosmic::iced::time::every(Duration::from_secs(1)).map(|_| Message::StatsTick));
        }
        if self.view_active("media") && self.chosen().is_some_and(Player::playing) {
            subs.push(cosmic::iced::time::every(Duration::from_secs(1)).map(|_| Message::Tick));
        }
        if self.timer.ends_at.is_some() {
            subs.push(cosmic::iced::time::every(Duration::from_millis(250)).map(|_| Message::Tick));
        }
        if self.popup.is_some() {
            subs.push(keyboard::listen().map(Message::Key));
        }
        if self.animating(Instant::now()) {
            subs.push(window::frames().map(|(_, at)| Message::Frame(at)));
        }
        Subscription::batch(subs)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        // Frames only step springs; everything else may change what the pill shows.
        let frame = matches!(message, Message::Frame(_));
        let task = self.handle(message);
        if frame {
            return task;
        }
        Task::batch([task, self.sync()])
    }

    fn view(&self) -> Element<'_, Message> {
        self.view_pill()
    }

    fn view_window(&self, id: window::Id) -> Element<'_, Message> {
        if Some(id) == self.popup {
            self.view_island()
        } else {
            Space::new().into()
        }
    }

    fn style(&self) -> Option<cosmic::iced::theme::Style> {
        Some(cosmic::applet::style())
    }
}

impl Nublet {
    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Noop | Message::Tick => {}
            Message::Frame(at) => return self.frame(at),
            Message::PopupClosed(id) => {
                if self.popup == Some(id) {
                    self.popup = None;
                    self.closing = false;
                    self.popup_closed_at = Some(Instant::now());
                    self.leave_settings();
                    if self.ui == Ui::Open {
                        self.set_ui(if self.hovered { Ui::Hover } else { Ui::Collapsed });
                    }
                }
            }
            Message::DestroyPopup => {
                if let Some(id) = self.popup.take() {
                    self.closing = false;
                    self.popup_closed_at = Some(Instant::now());
                    return cosmic::task::message(cosmic::Action::Surface(destroy_popup(id)));
                }
            }
            Message::PillEnter => {
                self.hovered = true;
                if self.ui != Ui::Open {
                    self.set_ui(Ui::Hover);
                }
                self.last_frame = None;
            }
            Message::PillExit => {
                self.hovered = false;
                self.pressed = false;
                self.scale.target = 1.0;
                if self.ui != Ui::Open {
                    self.set_ui(Ui::Collapsed);
                }
                self.last_frame = None;
            }
            Message::PillPress => {
                self.pressed = true;
                if self.ui != Ui::Open {
                    self.scale.target = PRESS_SCALE;
                    self.scale_params = press();
                    self.last_frame = None;
                }
            }
            Message::PillRelease => {
                let was_pressed = std::mem::take(&mut self.pressed);
                self.scale.target = 1.0;
                self.scale_params = press();
                self.last_frame = None;
                // A press that dismissed the popup should not reopen it.
                let just_closed = self.popup_closed_at.is_some_and(|t| t.elapsed() < Duration::from_millis(250));
                if was_pressed && !just_closed {
                    return if self.popup.is_some() && !self.closing { self.close() } else { self.open() };
                }
            }
            Message::Close => return self.close(),
            Message::Key(keyboard::Event::KeyPressed { key: keyboard::Key::Named(keyboard::key::Named::Escape), .. }) => {
                return self.close();
            }
            Message::Key(_) => {}
            Message::Preset(preset) => {
                let mut next = self.config.clone();
                next.preset = preset.into();
                self.set_config(next);
                return self.on_view_shown();
            }
            Message::Tab(id) => {
                let ids = self.widgets();
                let index = |t: Option<&str>| t.and_then(|t| ids.iter().position(|i| *i == t));
                let was_settings = self.settings.is_some();
                self.leave_settings();
                if self.tab != Some(id) || was_settings {
                    let direction = if index(Some(id)) > index(self.tab) { 1.0 } else { -1.0 };
                    self.tab_switch = Some((Instant::now(), direction));
                    self.tab = Some(id);
                    self.last_frame = None;
                    self.retarget();
                    return self.on_view_shown();
                }
            }
            Message::Gear => {
                if self.settings.is_some() {
                    self.leave_settings();
                    return self.on_view_shown();
                }
                self.hook = hook_install::status();
                self.settings = Some(SettingsForm {
                    font: self.config.font_family.clone(),
                    player: self.config.preferred_player.clone(),
                    gpu: self.config.gpu_pci.clone(),
                    city: self.config.weather_city.clone(),
                    feeds: self.config.calendar_feeds.join(", "),
                    address: self.config.gmail_address.clone(),
                    ..SettingsForm::default()
                });
                self.tab_switch = Some((Instant::now(), 1.0));
                self.last_frame = None;
                return Task::perform(feed::has_app_password(), |known| cosmic::Action::App(Message::PasswordKnown(known)));
            }
            Message::ViewSize(size) => {
                if (size.height - self.view_height).abs() >= 0.5 {
                    self.view_height = size.height;
                    self.retarget();
                    self.last_frame = None;
                }
            }

            // ---------- Claude ----------
            Message::Claude(sessions) => {
                let now = Instant::now();
                let animate = self.view_active("claude");
                for (id, s) in &sessions {
                    match self.sessions.get(id) {
                        Some(old) if old.state != s.state && s.state == ClaudeState::Done && animate => {
                            self.claude_pop.insert(id.clone(), now);
                        }
                        None if animate => {
                            self.claude_rows.insert(id.clone(), now);
                        }
                        _ => {}
                    }
                }
                self.claude_pop.retain(|id, at| sessions.contains_key(id) && at.elapsed() < Duration::from_secs(1));
                self.sessions = sessions;
                self.last_frame = None;
            }
            Message::ClaudeAnswer(id, answer) => {
                let Some(session) = self.sessions.get_mut(&id) else { return Task::none() };
                let Some(request) = session.request.take() else { return Task::none() };
                session.state = if answer == "terminal" { ClaudeState::Terminal } else { ClaudeState::Working };
                claude::respond(&request, answer);
                if answer == "terminal" {
                    return self.update(Message::ClaudeFocus(id));
                }
                if !self.sessions.values().any(|s| s.request.is_some()) {
                    return self.close();
                }
            }
            Message::ClaudeFocus(id) => {
                if let Some(session) = self.sessions.get(&id) {
                    claude::focus(session);
                }
                return self.close();
            }

            // ---------- system ----------
            Message::System(event) => match event {
                system::Event::Volume { icon, percent, fraction } => self.set_activity(
                    "volume",
                    Some(Activity {
                        icon: Some(icon),
                        text: Some(format!("{percent}%")),
                        level: Some(fraction),
                        key: "volume".into(),
                        until: Some(Instant::now() + Duration::from_millis(VOLUME_SECONDS)),
                        ..Activity::new("volume", 80)
                    }),
                ),
                system::Event::Headphones { model, percent } => self.set_activity(
                    "headphones",
                    Some(Activity {
                        icon: Some("audio-headphones-symbolic"),
                        text: Some(format!("{model} · {percent}%")),
                        key: model,
                        until: Some(Instant::now() + Duration::from_millis(HEADPHONES_SECONDS)),
                        ..Activity::new("headphones", 70)
                    }),
                ),
                system::Event::Microphone(on) => self.mic = on,
                system::Event::Camera(on) => self.camera = on,
            },

            // ---------- media ----------
            Message::Media(event) => match event {
                media::Event::Ready(tx) => self.media_tx = Some(tx),
                media::Event::Player(player) => {
                    self.players.insert(player.name.clone(), *player);
                    self.last_frame = None;
                }
                media::Event::Position(name, position) => {
                    if let Some(p) = self.players.get_mut(&name) {
                        p.position = position;
                        p.position_at = Instant::now();
                    }
                }
                media::Event::Removed(name) => {
                    self.players.remove(&name);
                }
            },
            Message::MediaControl(method) => {
                if let (Some(tx), Some(p)) = (&self.media_tx, self.chosen()) {
                    let _ = tx.send(media::Command::Call(p.name.clone(), method));
                }
            }
            Message::MediaSeek(fraction) => {
                if let (Some(tx), Some(p)) = (&self.media_tx, self.chosen()) {
                    if let (true, Some(track)) = (p.can_seek && p.length > 0.0, p.track_id.clone()) {
                        let target = (p.length * 1e6 * fraction as f64).round() as i64;
                        let _ = tx.send(media::Command::Seek(p.name.clone(), track, target));
                    }
                }
            }
            Message::Art(url, handle) => {
                if self.art_url.as_deref() == Some(url.as_str()) {
                    self.art = handle.map(Art::Image).unwrap_or(Art::Placeholder);
                }
            }
            Message::Lyrics(url, lines) => {
                if self.lyrics_url.as_deref() == Some(url.as_str()) {
                    self.lyrics = lines;
                }
            }

            // ---------- stats ----------
            Message::StatsTick => {
                let pinned = self.config.gpu_pci.clone();
                let sensors = self.sensors.clone().filter(|s| s.pinned == pinned);
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let sensors = sensors.unwrap_or_else(|| Sensors::find(&pinned));
                            let sample = stats::poll(&sensors);
                            (sensors, sample)
                        })
                        .await
                        .ok()
                    },
                    |r| cosmic::Action::App(r.map(|r| Message::Stats(Box::new(r))).unwrap_or(Message::Noop)),
                );
            }
            Message::Stats(result) => {
                let (sensors, sample) = *result;
                self.sensors = Some(sensors);
                let degrees = |v: Option<i64>| v.map(|v| format!("{v}°C"));
                let t = &mut self.stats;
                if let Some(prev) = &self.stats_prev {
                    t.cpu = format!("{}%", cpu_percent(prev.cpu, sample.cpu));
                    let seconds = sample.at.duration_since(prev.at).as_secs_f64().max(0.001);
                    t.down = format_rate(sample.net.0.saturating_sub(prev.net.0) as f64 / seconds);
                    t.up = format_rate(sample.net.1.saturating_sub(prev.net.1) as f64 / seconds);
                }
                t.cpu_temp = degrees(sample.cpu_temp).unwrap_or_default();
                t.gpu = sample.gpu_busy.map(|g| format!("{g}%")).unwrap_or_else(|| "-".into());
                t.gpu_temp = degrees(sample.gpu_temp).unwrap_or_default();
                t.ram = format!("{} GiB", format_gib(sample.mem_used));
                t.ram_total = format!("of {} GiB", format_gib(sample.mem_total));
                t.nvme = degrees(sample.nvme_temp).unwrap_or_else(|| "-".into());
                self.stats_prev = Some(sample);
            }

            // ---------- timer ----------
            Message::TimerSet(minutes) => {
                let d = Duration::from_secs(minutes * 60);
                self.timer = Timer { duration: d, remaining: d, ..Timer::default() };
                self.set_activity("timer", None);
            }
            Message::TimerAdd(minutes) => {
                let d = Duration::from_secs(minutes * 60);
                match &mut self.timer.ends_at {
                    Some(end) => *end += d,
                    None => self.timer.remaining += d,
                }
            }
            Message::TimerToggle => match self.timer.ends_at {
                Some(_) => {
                    self.timer.remaining = self.timer.left();
                    self.timer.ends_at = None;
                    self.set_activity("timer", None);
                }
                None => {
                    if self.timer.remaining.is_zero() {
                        self.timer.remaining = self.timer.duration;
                    }
                    self.timer.ends_at = Some(Instant::now() + self.timer.remaining);
                }
            },
            Message::TimerReset => {
                let d = self.timer.duration;
                self.timer = Timer { duration: d, remaining: d, ..Timer::default() };
                self.set_activity("timer", None);
            }

            // ---------- clipboard ----------
            Message::Clip(event) => match event {
                clipboard::Event::Copied(text) => {
                    self.clip_error = None;
                    self.clips.retain(|c| *c != text);
                    self.clips.insert(0, text);
                    self.clips.truncate(clipboard::LIMIT);
                }
                clipboard::Event::Unavailable(message) => self.clip_error = Some(message),
            },
            Message::ClipCopy(index) => {
                if let Some(text) = self.clips.get(index).cloned() {
                    let close = self.close();
                    return Task::batch([cosmic::iced::clipboard::write(text), close]);
                }
            }
            Message::ClipClear => self.clips.clear(),

            // ---------- weather, calendar, feeds ----------
            Message::Weather(result) => self.weather = Some(result),
            Message::Calendar(result) => self.calendar = Some(result),
            Message::FeedPoll => {
                let ids: Vec<&'static str> = ["gmail", "github"].into_iter().filter(|id| self.has(id)).collect();
                return Task::batch(ids.into_iter().map(|id| self.fetch_feed(id)).collect::<Vec<_>>());
            }
            Message::Feed(id, outcome) => {
                if !self.has(id) {
                    return Task::none();
                }
                let (title, feed_icon) = view_info(id);
                let state = self.feeds.entry(id).or_default();
                state.loading = false;
                match outcome {
                    Err(message) => {
                        state.items.clear();
                        state.message = Some(message);
                    }
                    Ok(items) => {
                        let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
                        let fresh = match &state.known {
                            Some(known) => ids.iter().filter(|i| !known.contains(i)).count(),
                            None => 0,
                        };
                        state.known = Some(ids.clone());
                        state.message = items.is_empty().then(|| "All caught up".to_string());
                        state.items = items;
                        if fresh > 0 {
                            self.set_activity(
                                id,
                                Some(Activity {
                                    icon: Some(feed_icon),
                                    icon_color: Some(style::STATE_FEED),
                                    text: Some(format!("{title} · {fresh} new")),
                                    key: ids.join(","),
                                    pop: true,
                                    until: Some(Instant::now() + Duration::from_secs(FEED_NEW_SECONDS)),
                                    ..Activity::new(id, 60)
                                }),
                            );
                        }
                    }
                }
            }
            Message::Open(uri) => {
                feed::open_uri(&uri);
                return self.close();
            }

            // ---------- settings ----------
            Message::Form(field, value) => {
                if let Some(form) = &mut self.settings {
                    match field {
                        FormField::Font => form.font = value,
                        FormField::Player => form.player = value,
                        FormField::Gpu => form.gpu = value,
                        FormField::City => form.city = value,
                        FormField::Feeds => form.feeds = value,
                        FormField::Address => form.address = value,
                        FormField::Password => form.password = value,
                    }
                }
            }
            Message::FormSubmit => {
                if let Some(form) = self.settings.clone() {
                    self.apply_form(&form);
                    if !form.password.is_empty() {
                        if let Some(f) = &mut self.settings {
                            f.password.clear();
                            f.note = Some("Saving…".into());
                        }
                        return Task::perform(
                            async move { feed::set_app_password(form.password).await.map(|_| true) },
                            |r| cosmic::Action::App(Message::PasswordSaved(r)),
                        );
                    }
                }
            }
            Message::PasswordSaved(result) => {
                if let Some(form) = &mut self.settings {
                    form.note = Some(match &result {
                        Ok(_) => "App password saved in the keyring".into(),
                        Err(e) => format!("Couldn't save to the keyring: {e}"),
                    });
                    form.password_saved = result.is_ok();
                }
                self.feeds.remove("gmail");
                if self.has("gmail") {
                    return self.fetch_feed("gmail");
                }
            }
            Message::PasswordKnown(known) => {
                if let Some(form) = &mut self.settings {
                    form.password_saved = known;
                }
            }
            Message::Motion(key, delta) => {
                let mut next = self.config.clone();
                if key == "speed" {
                    next.motion_speed = (next.motion_speed + delta).clamp(50, 200);
                } else {
                    next.motion_bounce = (next.motion_bounce + delta).clamp(0, 40);
                }
                self.set_config(next);
            }
            Message::Lyrics2(on) => {
                let mut next = self.config.clone();
                next.lyrics = on;
                self.set_config(next);
            }
            Message::Fahrenheit(on) => {
                let mut next = self.config.clone();
                next.fahrenheit = on;
                self.set_config(next);
            }
            Message::WidgetToggle(preset, id, on) => {
                let mut next = self.config.clone();
                next.toggle_widget(preset, id, on);
                self.set_config(next);
            }
            Message::HookToggle => {
                self.hook = match hook_install::toggle() {
                    Ok(()) => hook_install::status(),
                    Err(e) => (hook_install::status().0, e),
                };
            }
        }
        Task::none()
    }

    // ---------- the pill ----------

    fn view_pill(&self) -> Element<'_, Message> {
        let now = Instant::now();
        let panel_h = self.panel_height();
        let edge = self.edge();
        let (w, h, r) = (self.pill.w(), self.pill.h(), self.pill.r());
        let surface_w = (w + 2.0 * EAR).ceil();
        let activity = activities::pick(&self.activities, now);

        let shape = canvas(Pill { width: w, height: h, radius: r, scale: self.scale.value, edge })
            .width(Length::Fixed(surface_w))
            .height(Length::Fixed(panel_h));

        let mut items: Vec<Element<'_, Message>> = Vec::new();
        let pop = if since(self.icon_pop, now).is_some_and(|t| t < 320.0) {
            0.6 + 0.4 * style::ease_out_back(since(self.icon_pop, now).unwrap() / 320.0)
        } else {
            1.0
        };
        if let Some(a) = activity {
            match &a.art {
                Some(Art::Image(handle)) => items.push(
                    cosmic::iced::widget::image(handle.clone())
                        .width(Length::Fixed(18.0))
                        .height(Length::Fixed(18.0))
                        .border_radius(4.0)
                        .into(),
                ),
                Some(Art::Placeholder) => items.push(icon("audio-x-generic-symbolic", 18, WHITE)),
                None => {
                    if let Some(name) = a.icon {
                        let base = if a.icon_small { 8.0 } else { 14.0 };
                        let size = (base * pop).round().max(1.0) as u16;
                        items.push(
                            container(icon(name, size, a.icon_color.unwrap_or(WHITE)))
                                .center(Length::Fixed(base))
                                .into(),
                        );
                    }
                }
            }
        }

        // The label fades in over the old one, which fades out.
        let label_w = text_width(&self.compact_text, TEXT, style::semibold()).max(1.0);
        let fade_in = progress(self.label_in, now, 30.0, 200.0);
        let size = TEXT * (0.96 + 0.04 * fade_in);
        let mut layers: Vec<Element<'_, Message>> = Vec::new();
        if let Some((ghost, at)) = &self.ghost {
            let t = since(Some(*at), now).unwrap_or(1000.0);
            if t < 90.0 {
                let alpha = 1.0 - style::ease_out(t / 90.0);
                layers.push(one_line(ghost.clone(), TEXT, style::semibold(), white(alpha)).into());
            }
        }
        layers.push(
            container(one_line(self.compact_text.clone(), size, style::semibold(), white(fade_in)))
                .center_x(Length::Fixed(label_w))
                .into(),
        );
        items.push(container(stack(layers)).width(Length::Fixed(label_w)).clip(true).into());

        if let Some(level) = activity.and_then(|a| a.level) {
            let fill = (LEVEL_WIDTH * level.clamp(0.0, 1.0)).round();
            items.push(
                container(
                    container(Space::new().width(Length::Fixed(fill)).height(Length::Fixed(4.0)))
                        .style(style::filled(WHITE, 2.0)),
                )
                .width(Length::Fixed(LEVEL_WIDTH))
                .height(Length::Fixed(4.0))
                .style(style::filled(white(0.2), 2.0))
                .into(),
            );
        }
        if let Some(badge) = activity.and_then(|a| a.badge.clone()) {
            items.push(label(badge, SMALL, style::semibold(), DIM).into());
        }
        if activity.is_some_and(|a| a.bars) {
            items.push(
                canvas(Bars { phase_ms: now.duration_since(self.epoch).as_secs_f32() * 1000.0, animate: true })
                    .width(Length::Fixed(BARS_WIDTH))
                    .height(Length::Fixed(12.0))
                    .into(),
            );
        }
        for (on, color) in [(self.mic, style::MIC), (self.camera, style::CAMERA)] {
            if on {
                items.push(
                    container(Space::new().width(Length::Fixed(6.0)).height(Length::Fixed(6.0)))
                        .style(style::filled(color, 3.0))
                        .into(),
                );
            }
        }

        let compact = row(items).spacing(COMPACT_SPACING).align_y(Alignment::Center);
        let body = container(compact).center_x(Length::Fixed(surface_w)).center_y(Length::Fixed(h));
        let placed = container(body).width(Length::Fixed(surface_w)).height(Length::Fixed(panel_h)).align_y(match edge {
            Edge::Top => alignment::Vertical::Top,
            Edge::Bottom => alignment::Vertical::Bottom,
            Edge::None => alignment::Vertical::Center,
        });

        let pill = mouse_area(stack![shape, placed])
            .on_enter(Message::PillEnter)
            .on_exit(Message::PillExit)
            .on_press(Message::PillPress)
            .on_release(Message::PillRelease)
            .interaction(cosmic::iced::mouse::Interaction::Pointer);
        self.core.applet.autosize_window(pill).into()
    }

    // ---------- the island ----------

    fn view_island(&self) -> Element<'_, Message> {
        let now = Instant::now();
        let (w, h, r) = (self.island.w(), self.island.h(), self.island.r());

        // Content fades in after the morph starts and out quickly on close.
        let mut opacity = if self.ui == Ui::Open { progress(self.revealed_at, now, 60.0, 200.0) } else { 0.0 };
        if self.ui != Ui::Open {
            if let Some(t) = since(self.hidden_at, now) {
                opacity = 1.0 - style::ease_out((t / 90.0).min(1.0));
            }
        }
        let drop = (1.0 - opacity) * 6.0;

        let view_area_h = (self.open_height() - PAD * 2.0 - HEADER_HEIGHT - CONTENT_SPACING).max(1.0);
        let (switch_alpha, switch_dx) = match self.tab_switch {
            Some((at, dir)) => {
                let p = progress(Some(at), now, 0.0, 180.0);
                (p, (1.0 - p) * 10.0 * dir)
            }
            None => (1.0, 0.0),
        };
        let body = if self.settings.is_some() { self.view_settings() } else { self.view_tab() };
        let measured = sensor(body).on_show(Message::ViewSize).on_resize(Message::ViewSize);
        let shifted = container(measured).padding(Padding {
            left: (10.0 + switch_dx).max(0.0),
            right: (10.0 - switch_dx).max(0.0),
            ..Padding::ZERO
        });
        let view_area = scrollable(shifted)
            .width(Length::Fixed(INNER_WIDTH + 20.0))
            .height(Length::Fixed(view_area_h))
            .direction(scrollable::Direction::Vertical(scrollable::Scrollbar::new().width(4).scroller_width(4).margin(2)));
        let view_area = stack![
            view_area,
            container(Space::new())
                .width(Length::Fill)
                .height(Length::Fill)
                .style(style::filled(Color { a: 1.0 - switch_alpha, ..Color::BLACK }, 0.0))
        ];

        // The view area has a 10px gutter each side so a tab can slide in without reflowing.
        let content = column![container(self.view_header()).padding([0, 10]), view_area]
            .spacing(CONTENT_SPACING)
            .padding(Padding { top: PAD - drop, left: PAD - 10.0, right: PAD - 10.0, bottom: PAD });
        let faded = stack![
            content,
            container(Space::new())
                .width(Length::Fill)
                .height(Length::Fill)
                .style(style::filled(Color { a: 1.0 - opacity, ..Color::BLACK }, 0.0))
        ];

        let inner = Size::new(OPEN_WIDTH, self.open_height());
        let island = container(reveal(faded, Size::new(w, h), inner)).style(style::island(r)).clip(true);
        let island = mouse_area(island).on_press(Message::Noop);
        let placed = container(island).width(Length::Fill).height(Length::Fill).align_x(alignment::Horizontal::Center).align_y(
            if self.edge() == Edge::Bottom { alignment::Vertical::Bottom } else { alignment::Vertical::Top },
        );
        // A click outside the island closes it, like the extension's modal grab.
        mouse_area(placed).on_press(Message::Close).into()
    }

    fn view_header(&self) -> Element<'_, Message> {
        let segments = PRESETS.iter().map(|(id, name)| {
            button(label(*name, TEXT * 0.9, style::semibold(), WHITE))
                .padding([3, 10])
                .class(style::button_class(style::segment(self.config.preset == *id)))
                .on_press(Message::Preset(id))
                .into()
        });
        let presets = container(row(segments.collect::<Vec<_>>())).padding(2).style(style::filled(white(0.08), 99.0));
        let tabs = self.widgets().into_iter().map(|id| {
            let (_, name) = view_info(id);
            let checked = self.settings.is_none() && self.tab == Some(id);
            let fg = if checked { WHITE } else { DIM };
            button(icon(name, 16, fg)).padding(6).class(style::button_class(style::tab(checked))).on_press(Message::Tab(id)).into()
        });
        let tabs = container(row(tabs.collect::<Vec<_>>()).spacing(2)).center_x(Length::Fill);
        let gear = button(icon("emblem-system-symbolic", 16, if self.settings.is_some() { WHITE } else { DIM }))
            .padding(6)
            .class(style::button_class(style::tab(self.settings.is_some())))
            .on_press(Message::Gear);
        row![presets, tabs, gear].spacing(8).align_y(Alignment::Center).height(Length::Fixed(HEADER_HEIGHT)).width(Length::Fixed(INNER_WIDTH)).into()
    }

    fn view_tab(&self) -> Element<'_, Message> {
        let content: Element<'_, Message> = match self.tab {
            Some("claude") => self.view_claude(),
            Some("stats") => self.view_stats(),
            Some("media") => self.view_media(),
            Some("timer") => self.view_timer(),
            Some("clipboard") => self.view_clipboard(),
            Some("weather") => self.view_weather(),
            Some("calendar") => self.view_calendar(),
            Some(id @ ("gmail" | "github")) => self.view_feed(id),
            _ => empty("Pick some tabs with the gear"),
        };
        container(content).width(Length::Fixed(INNER_WIDTH)).into()
    }

    fn view_claude(&self) -> Element<'_, Message> {
        let now = Instant::now();
        let mut sessions: Vec<&Session> = self.sessions.values().collect();
        sessions.sort_by(|a, b| a.state.urgency().cmp(&b.state.urgency()).then(b.updated.total_cmp(&a.updated)));
        if sessions.is_empty() {
            return empty("No Claude sessions");
        }
        let rows = sessions.into_iter().enumerate().map(|(i, s)| {
            let (_, icon_name, color) = state_look(s.state);
            let small = matches!(s.state, ClaudeState::Idle | ClaudeState::Working | ClaudeState::Terminal);
            let pop = match since(self.claude_pop.get(&s.id).copied(), now) {
                Some(t) if t < 320.0 => 0.6 + 0.4 * style::ease_out_back(t / 320.0),
                _ => 1.0,
            };
            let base = if small { 8.0 } else { 14.0 };
            let name = s.name();
            let head = row![
                container(icon(icon_name, (base * pop).round().max(1.0) as u16, color)).center(Length::Fixed(14.0)),
                button(one_line(name, TEXT, style::semibold(), WHITE))
                    .padding([2, 6])
                    .class(style::button_class(style::card_button(8.0, false)))
                    .on_press(Message::ClaudeFocus(s.id.clone())),
                container(one_line(status_text(s), TEXT, style::medium(), DIM)).width(Length::Fill),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            let mut body = column![head].spacing(8);
            if s.state == ClaudeState::Permission && s.request.is_some() {
                let request = container(label(format!("{}  {}", s.tool, s.detail), TEXT * 0.9, style::mono(Weight::Normal), white(0.88)))
                    .padding([6, 8])
                    .width(Length::Fill)
                    .style(style::request_box);
                let mut actions = vec![action("Allow once", Act::Allow, Message::ClaudeAnswer(s.id.clone(), "allow"))];
                if s.can_always {
                    actions.push(action("Always allow", Act::Plain, Message::ClaudeAnswer(s.id.clone(), "always")));
                }
                actions.push(action("Deny", Act::Deny, Message::ClaudeAnswer(s.id.clone(), "deny")));
                actions.push(action("Open terminal", Act::Plain, Message::ClaudeAnswer(s.id.clone(), "terminal")));
                body = body.push(column![request, row(actions).spacing(6)].spacing(8));
            }
            // Rows slide in: staggered when the island opens, alone when a session appears.
            let (at, delay) = match self.claude_rows.get(&s.id) {
                Some(at) => (Some(*at), 0.0),
                None => (self.revealed_at.filter(|_| self.tab_switch.is_none()), 60.0 + 40.0 * i.min(5) as f32),
            };
            let p = progress(at, now, delay, 200.0);
            stack![
                card(body),
                container(Space::new()).width(Length::Fill).height(Length::Fill).style(style::filled(Color { a: 1.0 - p, ..Color::BLACK }, 16.0))
            ]
            .into()
        });
        column(rows.collect::<Vec<_>>()).spacing(6).into()
    }

    fn view_stats(&self) -> Element<'_, Message> {
        let t = &self.stats;
        let tile = |name: &'static str, value: &str, detail: &str| -> Element<'_, Message> {
            card(
                column![
                    label(name, SMALL, style::medium(), DIM),
                    label(if value.is_empty() { "-".to_string() } else { value.to_string() }, TEXT * 1.35, style::bold(), WHITE),
                    label(if detail.is_empty() { " ".to_string() } else { detail.to_string() }, SMALL, style::medium(), DIM),
                ]
                .spacing(2),
            )
            .into()
        };
        column![
            row![tile("CPU", &t.cpu, &t.cpu_temp), tile("GPU", &t.gpu, &t.gpu_temp), tile("Memory", &t.ram, &t.ram_total)].spacing(6),
            row![tile("NVMe", &t.nvme, "Composite"), tile("Download", &t.down, ""), tile("Upload", &t.up, "")].spacing(6),
        ]
        .spacing(6)
        .into()
    }

    fn view_media(&self) -> Element<'_, Message> {
        let player = self.chosen();
        let (title, artist, source, now, length, playing) = match player {
            Some(p) => (
                if p.title.is_empty() { "Unknown title".to_string() } else { p.title.clone() },
                p.artists.join(", ").to_uppercase(),
                p.short_name().split('.').next().unwrap_or("").to_uppercase(),
                p.now().min(if p.length > 0.0 { p.length } else { f64::INFINITY }),
                p.length,
                p.playing(),
            ),
            None => ("Nothing playing".into(), String::new(), String::new(), 0.0, 0.0, false),
        };
        let progress = if length > 0.0 { (now / length).clamp(0.0, 1.0) as f32 } else { 0.0 };
        let angle = ((now * 300.0) % 360.0).to_radians() as f32;
        let tape = canvas(Cassette::<Message> {
            title,
            artist,
            source,
            elapsed: media::format_time(now),
            length: if length > 0.0 { media::format_time(length) } else { String::new() },
            progress,
            angle,
            on_seek: player.filter(|p| p.can_seek).map(|_| Message::MediaSeek as fn(f32) -> Message),
        })
        .width(Length::Fixed(cassette::W))
        .height(Length::Fixed(cassette::H));

        let control = |name: &'static str, method: &'static str, play: bool| -> Element<'_, Message> {
            let size = if play { 30.0 } else { 24.0 };
            let b = button(container(icon(name, if play { 14 } else { 12 }, WHITE)).center(Length::Fill))
                .width(Length::Fixed(size))
                .height(Length::Fixed(size))
                .padding(0)
                .class(style::button_class(style::tape_button(play)));
            if player.is_some() { b.on_press(Message::MediaControl(method)).into() } else { b.into() }
        };
        let bay = cassette::BAY_Y + 19.0;
        let tape = stack![
            tape,
            pin(control("media-skip-backward-symbolic", "Previous", false)).x(143.0 - 12.0).y(bay - 12.0),
            pin(control(if playing { "media-playback-pause-symbolic" } else { "media-playback-start-symbolic" }, "PlayPause", true))
                .x(cassette::W / 2.0 - 15.0)
                .y(bay - 15.0),
            pin(control("media-skip-forward-symbolic", "Next", false)).x(cassette::W - 143.0 - 12.0).y(bay - 12.0),
        ];
        let mut col = column![container(tape).center_x(Length::Fill)].spacing(14);
        if let (Some(line), _) = self.current_lyric() {
            col = col.push(container(one_line(line, TEXT, style::medium(), WHITE)).center_x(Length::Fill));
        }
        col.into()
    }

    fn view_timer(&self) -> Element<'_, Message> {
        let running = self.timer.ends_at.is_some();
        let presets: Vec<Element<'_, Message>> = TIMER_PRESETS
            .iter()
            .map(|m| action(format!("{m}m"), Act::Plain, Message::TimerSet(*m)))
            .chain(std::iter::once(action("+1m", Act::Plain, Message::TimerAdd(1))))
            .collect();
        let controls = row![
            action(if running { "Pause" } else { "Start" }, Act::Allow, Message::TimerToggle),
            action("Reset", Act::Plain, Message::TimerReset)
        ]
        .spacing(6);
        card(
            column![
                container(label(format_timer(self.timer.left()), TEXT * 2.6, style::bold(), WHITE)).center_x(Length::Fill),
                container(row(presets).spacing(6)).center_x(Length::Fill),
                container(controls).center_x(Length::Fill),
            ]
            .spacing(10),
        )
        .padding([14, 12])
        .into()
    }

    fn view_clipboard(&self) -> Element<'_, Message> {
        let head = row![
            container(label("Kept in memory only, cleared on logout", SMALL, style::medium(), DIM)).width(Length::Fill),
            action("Clear", Act::Plain, Message::ClipClear)
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .padding([0, 4]);
        let mut list = column![].spacing(6);
        if let Some(error) = &self.clip_error {
            list = list.push(empty(error.clone()));
        } else if self.clips.is_empty() {
            list = list.push(empty("Copy something and it shows up here"));
        }
        for (i, clip) in self.clips.iter().enumerate() {
            let flat = clip.split_whitespace().collect::<Vec<_>>().join(" ");
            list = list.push(
                button(one_line(flat, TEXT, style::regular(), white(0.88)))
                    .padding([8, 12])
                    .width(Length::Fill)
                    .class(style::button_class(style::card_button(16.0, true)))
                    .on_press(Message::ClipCopy(i)),
            );
        }
        column![head, list].spacing(6).into()
    }

    fn view_weather(&self) -> Element<'_, Message> {
        let body: Element<'_, Message> = match &self.weather {
            _ if self.config.weather_city.trim().is_empty() => column![
                empty("Pick a city for the weather."),
                action("Open settings", Act::Plain, Message::Gear)
            ]
            .into(),
            None => empty("Loading weather…"),
            Some(Err(e)) => empty(format!("Weather is unavailable right now. {e}")),
            Some(Ok(report)) => {
                let now = row![
                    icon(report.icon, 44, WHITE),
                    column![
                        label(report.temp.clone(), TEXT * 2.0, style::bold(), WHITE),
                        dim(format!("{} · {}", report.summary, report.location)),
                    ]
                ]
                .spacing(14)
                .align_y(Alignment::Center);
                let hours = report.hours.iter().map(|hour| {
                    container(
                        column![
                            label(hour.time.clone(), SMALL, style::medium(), DIM),
                            icon(hour.icon, 16, WHITE),
                            label(hour.temp.clone(), SMALL, style::regular(), WHITE),
                        ]
                        .spacing(4)
                        .align_x(Alignment::Center),
                    )
                    .center_x(Length::Fill)
                    .padding([6, 0])
                    .style(style::filled(white(0.05), 10.0))
                    .into()
                });
                column![now, row(hours.collect::<Vec<_>>()).spacing(6)].spacing(12).into()
            }
        };
        card(body).into()
    }

    fn view_calendar(&self) -> Element<'_, Message> {
        let events = match &self.calendar {
            _ if self.config.calendar_feeds.is_empty() => {
                return column![
                    empty("No calendars yet. Add an .ics link or file in settings."),
                    action("Open settings", Act::Plain, Message::Gear)
                ]
                .into()
            }
            None => return empty("Loading…"),
            Some(Err(e)) => return empty(format!("Couldn't load: {e}")),
            Some(Ok(events)) => events,
        };
        let today = chrono::Local::now().date_naive();
        let mut col = column![].spacing(6);
        let mut any = false;
        for day in 0..2 {
            let date = today + chrono::Duration::days(day);
            let start = chrono::TimeZone::from_local_datetime(&chrono::Local, &date.and_time(chrono::NaiveTime::MIN)).earliest();
            let Some(start) = start else { continue };
            let end = start + chrono::Duration::days(1);
            let todays: Vec<&calendar::Event> = events.iter().filter(|e| e.start < end && (e.end > start || e.start >= start)).collect();
            if todays.is_empty() {
                continue;
            }
            any = true;
            col = col.push(container(label(if day == 0 { "Today" } else { "Tomorrow" }, SMALL, style::semibold(), DIM)).padding(Padding { top: 4.0, left: 4.0, right: 4.0, bottom: 0.0 }));
            for e in todays {
                let time = if e.start <= start && e.end >= end { "All day".to_string() } else { e.start.format("%H:%M").to_string() };
                col = col.push(card(
                    row![
                        container(label(time, TEXT, style::semibold(), DIM)).width(Length::Fixed(56.0)),
                        container(one_line(e.summary.clone(), TEXT, style::medium(), WHITE)).width(Length::Fill),
                    ]
                    .spacing(12)
                    .align_y(Alignment::Center),
                ));
            }
        }
        if !any {
            return empty("Nothing today or tomorrow");
        }
        col.into()
    }

    fn view_feed(&self, id: &'static str) -> Element<'_, Message> {
        let Some(state) = self.feeds.get(id) else { return empty("Loading…") };
        let mut col = column![].spacing(6);
        if let Some(message) = &state.message {
            col = col.push(empty(message.clone()));
            if id == "gmail" && message.contains("settings") {
                col = col.push(action("Open settings", Act::Plain, Message::Gear));
            }
        }
        for item in &state.items {
            col = col.push(
                button(column![
                    one_line(item.title.clone(), TEXT, style::semibold(), WHITE),
                    one_line(item.subtitle.clone(), SMALL, style::medium(), DIM),
                ])
                .padding([8, 12])
                .width(Length::Fill)
                .class(style::button_class(style::card_button(16.0, true)))
                .on_press(Message::Open(item.uri.clone())),
            );
        }
        col.into()
    }

    // ---------- settings (the GNOME prefs window, inside the island) ----------

    fn view_settings(&self) -> Element<'_, Message> {
        let Some(form) = &self.settings else { return empty("") };
        let section = |title: &'static str| -> Element<'_, Message> {
            container(label(title, SMALL, style::semibold(), DIM)).padding(Padding { top: 6.0, left: 4.0, right: 4.0, bottom: 0.0 }).into()
        };
        let row_of = |title: String, subtitle: String, control: Element<'static, Message>| -> Element<'static, Message> {
            card(
                row![
                    column![label(title, TEXT, style::semibold(), WHITE), label(subtitle, SMALL, style::medium(), DIM)]
                        .spacing(2)
                        .width(Length::Fill),
                    control
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .into()
        };
        let input = |placeholder: &str, value: &str, field: FormField, secure: bool| -> Element<'static, Message> {
            let input = if secure {
                cosmic::widget::secure_input(placeholder.to_string(), value.to_string(), None, true)
            } else {
                cosmic::widget::text_input(placeholder.to_string(), value.to_string())
            };
            input.on_input(move |v| Message::Form(field, v)).on_submit(|_| Message::FormSubmit).width(Length::Fixed(220.0)).into()
        };
        let stepper = |key: &'static str, value: i32, step: i32| -> Element<'static, Message> {
            row![
                action("−", Act::Plain, Message::Motion(key, -step)),
                container(label(value.to_string(), TEXT, style::semibold(), WHITE)).center_x(Length::Fixed(40.0)),
                action("+", Act::Plain, Message::Motion(key, step)),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .into()
        };
        let toggle = |on: bool, f: fn(bool) -> Message| -> Element<'static, Message> { cosmic::widget::toggler(on).on_toggle(f).into() };

        let mut col = column![
            section("Appearance"),
            row_of("Font".into(), "Used by the pill and the island; empty is the system font".into(), input("System font", &form.font, FormField::Font, false)),
            section("Motion"),
            row_of("Speed".into(), "Percent; higher is snappier".into(), stepper("speed", self.config.motion_speed, 5)),
            row_of("Bounce".into(), "Higher bounces more when opening".into(), stepper("bounce", self.config.motion_bounce, 1)),
            section("Media"),
            row_of("Synced lyrics".into(), "Show the current line when a matching .lrc file sits next to the song".into(), toggle(self.config.lyrics, Message::Lyrics2)),
            row_of("Preferred player".into(), "For example spotify; empty means whichever is playing".into(), input("Any player", &form.player, FormField::Player, false)),
            section("Stats"),
            row_of("GPU PCI address".into(), "For example 0000:03:00.0; empty picks the most video memory".into(), input("Automatic", &form.gpu, FormField::Gpu, false)),
            section("Claude Code"),
            row_of(
                "Session hook".into(),
                self.hook.1.clone(),
                action(if self.hook.0 { "Remove" } else { "Install" }, if self.hook.0 { Act::Deny } else { Act::Allow }, Message::HookToggle)
            ),
            section("Weather"),
            row_of("City".into(), "Looked up on Open-Meteo".into(), input("City", &form.city, FormField::City, false)),
            row_of("Fahrenheit".into(), "Otherwise Celsius".into(), toggle(self.config.fahrenheit, Message::Fahrenheit)),
            section("Calendar"),
            row_of("Calendar feeds".into(), ".ics links or files, separated by commas".into(), input("https://…/basic.ics", &form.feeds, FormField::Feeds, false)),
            section("Gmail"),
            row_of("Address".into(), "Used when GNOME Online Accounts isn't running".into(), input("you@gmail.com", &form.address, FormField::Address, false)),
            row_of(
                "App password".into(),
                form.note.clone().unwrap_or_else(|| if form.password_saved { "Saved in the keyring; type a new one to replace it".into() } else { "From myaccount.google.com/apppasswords; press Enter to save".into() }),
                input("xxxx xxxx xxxx xxxx", &form.password, FormField::Password, true)
            ),
            section("Presets"),
        ]
        .spacing(6);
        for (preset, name) in PRESETS {
            let mut grid = column![label(format!("{name} tabs"), TEXT, style::semibold(), WHITE)].spacing(6);
            let ids: Vec<String> = if preset == "life" { self.config.life_widgets.clone() } else { self.config.dev_widgets.clone() };
            for (id, title, subtitle) in WIDGETS {
                let on = ids.iter().any(|w| w == id);
                grid = grid.push(
                    row![
                        column![label(title, TEXT, style::medium(), WHITE), label(subtitle, SMALL, style::medium(), DIM)].width(Length::Fill),
                        cosmic::widget::toggler(on).on_toggle(move |v| Message::WidgetToggle(preset, id, v)),
                    ]
                    .align_y(Alignment::Center),
                );
            }
            col = col.push(card(grid));
        }
        col.push(container(label("Text fields apply when you press Enter or leave settings.", SMALL, style::medium(), DIM)).padding(4))
            .into()
    }
}
