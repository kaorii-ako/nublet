//! MPRIS players over D-Bus, album art and synced lyrics. Backend half of `media.js`;
//! the cassette is drawn in `cassette.rs`.

use std::collections::HashMap;
use std::time::Instant;

use cosmic::iced::futures::{SinkExt, Stream, StreamExt};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use zbus::zvariant::{OwnedValue, Value};

pub const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const IFACE: &str = "org.mpris.MediaPlayer2.Player";
const MAX_ART_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    pub name: String,
    pub status: String,
    pub title: String,
    pub artists: Vec<String>,
    pub length: f64,
    pub art_url: Option<String>,
    pub track_id: Option<String>,
    pub url: Option<String>,
    pub rate: f64,
    pub can_seek: bool,
    pub position: f64,
    pub position_at: Instant,
    pub changed: Instant,
}

impl Player {
    pub fn playing(&self) -> bool {
        self.status == "Playing"
    }

    /// Where playback is now, extrapolated from the last reported position.
    pub fn now(&self) -> f64 {
        if !self.playing() {
            return self.position;
        }
        self.position + self.position_at.elapsed().as_secs_f64() * self.rate
    }

    pub fn short_name(&self) -> &str {
        self.name.strip_prefix(PREFIX).unwrap_or(&self.name)
    }
}

#[derive(Clone, Debug)]
pub enum Command {
    Call(String, &'static str),
    Seek(String, String, i64),
    RefreshPosition(String),
}

#[derive(Clone, Debug)]
pub enum Event {
    Ready(UnboundedSender<Command>),
    Player(Box<Player>),
    Position(String, f64),
    Removed(String),
}

fn string(v: Option<&OwnedValue>) -> Option<String> {
    match v.map(|v| &**v) {
        Some(Value::Str(s)) => Some(s.to_string()),
        Some(Value::ObjectPath(p)) => Some(p.to_string()),
        _ => None,
    }
}

fn number(v: Option<&OwnedValue>) -> Option<f64> {
    Some(match v.map(|v| &**v)? {
        Value::I64(n) => *n as f64,
        Value::U64(n) => *n as f64,
        Value::I32(n) => *n as f64,
        Value::U32(n) => *n as f64,
        Value::F64(n) => *n,
        _ => return None,
    })
}

fn snapshot(name: &str, props: &HashMap<String, OwnedValue>, position: f64) -> Player {
    let meta: HashMap<String, OwnedValue> = props
        .get("Metadata")
        .and_then(|m| m.try_clone().ok())
        .and_then(|m| HashMap::<String, OwnedValue>::try_from(m).ok())
        .unwrap_or_default();
    let artists = match meta.get("xesam:artist").map(|v| &**v) {
        Some(Value::Array(a)) => a.iter().filter_map(|v| if let Value::Str(s) = v { Some(s.to_string()) } else { None }).collect(),
        Some(Value::Str(s)) => vec![s.to_string()],
        _ => Vec::new(),
    };
    let now = Instant::now();
    Player {
        name: name.to_string(),
        status: string(props.get("PlaybackStatus")).unwrap_or_else(|| "Stopped".into()),
        title: string(meta.get("xesam:title")).unwrap_or_default(),
        artists,
        length: number(meta.get("mpris:length")).unwrap_or(0.0) / 1e6,
        art_url: string(meta.get("mpris:artUrl")).filter(|s| !s.is_empty()),
        track_id: string(meta.get("mpris:trackid")),
        url: string(meta.get("xesam:url")).filter(|s| !s.is_empty()),
        rate: number(props.get("Rate")).unwrap_or(1.0),
        can_seek: matches!(props.get("CanSeek").map(|v| &**v), Some(Value::Bool(true))),
        position,
        position_at: now,
        changed: now,
    }
}

async fn properties(conn: &zbus::Connection, name: &str) -> zbus::Result<zbus::fdo::PropertiesProxy<'static>> {
    zbus::fdo::PropertiesProxy::builder(conn).destination(name.to_string())?.path(PATH)?.build().await
}

async fn position(props: &zbus::fdo::PropertiesProxy<'_>) -> f64 {
    let iface = zbus::names::InterfaceName::from_static_str_unchecked(IFACE);
    match tokio::time::timeout(std::time::Duration::from_secs(1), props.get(iface, "Position")).await {
        Ok(Ok(v)) => number(Some(&v)).unwrap_or(0.0) / 1e6,
        _ => 0.0,
    }
}

async fn follow(conn: zbus::Connection, name: String, tx: UnboundedSender<Event>) -> zbus::Result<()> {
    let props = properties(&conn, &name).await?;
    let player = zbus::Proxy::new(&conn, name.clone(), PATH, IFACE).await?;
    let iface = zbus::names::InterfaceName::from_static_str_unchecked(IFACE);
    let mut changes = props.receive_properties_changed().await?;
    let mut seeks = player.receive_signal("Seeked").await?;
    let mut state = props.get_all(iface.clone()).await?;
    let _ = tx.send(Event::Player(Box::new(snapshot(&name, &state, position(&props).await))));
    loop {
        tokio::select! {
            change = changes.next() => {
                let Some(change) = change else { break };
                let Ok(args) = change.args() else { continue };
                if args.interface_name() != &iface {
                    continue;
                }
                if args.invalidated_properties().is_empty() {
                    for (key, value) in args.changed_properties() {
                        if let Ok(value) = OwnedValue::try_from(value) {
                            state.insert(key.to_string(), value);
                        }
                    }
                } else if let Ok(all) = props.get_all(iface.clone()).await {
                    state = all;
                }
                let _ = tx.send(Event::Player(Box::new(snapshot(&name, &state, position(&props).await))));
            }
            seek = seeks.next() => {
                let Some(seek) = seek else { break };
                if let Ok(us) = seek.body().deserialize::<i64>() {
                    let _ = tx.send(Event::Position(name.clone(), us as f64 / 1e6));
                }
            }
        }
        if tx.is_closed() {
            break;
        }
    }
    Ok(())
}

async fn command(conn: &zbus::Connection, command: Command, tx: &UnboundedSender<Event>) -> zbus::Result<()> {
    match command {
        Command::Call(name, method) => {
            let proxy = zbus::Proxy::new(conn, name, PATH, IFACE).await?;
            proxy.call_method(method, &()).await?;
        }
        Command::Seek(name, track, position) => {
            let proxy = zbus::Proxy::new(conn, name, PATH, IFACE).await?;
            let track = zbus::zvariant::ObjectPath::try_from(track)?;
            proxy.call_method("SetPosition", &(track, position)).await?;
        }
        Command::RefreshPosition(name) => {
            let props = properties(conn, &name).await?;
            let _ = tx.send(Event::Position(name, position(&props).await));
        }
    }
    Ok(())
}

pub fn watch() -> impl Stream<Item = Event> {
    cosmic::iced::stream::channel(32, async move |mut output| {
        let Ok(conn) = zbus::Connection::session().await else { return };
        let Ok(dbus) = zbus::fdo::DBusProxy::new(&conn).await else { return };
        let (command_tx, mut commands) = unbounded_channel::<Command>();
        let (tx, mut events) = unbounded_channel::<Event>();
        let _ = output.send(Event::Ready(command_tx)).await;

        let Ok(mut owners) = dbus.receive_name_owner_changed().await else { return };
        let mut tasks: HashMap<String, tokio::task::JoinHandle<()>> = HashMap::new();
        let add = |name: String, tasks: &mut HashMap<String, tokio::task::JoinHandle<()>>| {
            if let Some(task) = tasks.remove(&name) {
                task.abort();
            }
            let (conn, tx) = (conn.clone(), tx.clone());
            let key = name.clone();
            tasks.insert(key, tokio::spawn(async move {
                if let Err(e) = follow(conn, name.clone(), tx.clone()).await {
                    eprintln!("Nublet: media player {name}: {e}");
                    let _ = tx.send(Event::Removed(name));
                }
            }));
        };
        if let Ok(names) = dbus.list_names().await {
            for name in names.into_iter().map(|n| n.to_string()).filter(|n| n.starts_with(PREFIX)) {
                add(name, &mut tasks);
            }
        }
        loop {
            tokio::select! {
                change = owners.next() => {
                    let Some(change) = change else { break };
                    let Ok(args) = change.args() else { continue };
                    let name = args.name().to_string();
                    if !name.starts_with(PREFIX) {
                        continue;
                    }
                    if args.new_owner().is_some() {
                        add(name, &mut tasks);
                    } else {
                        if let Some(task) = tasks.remove(&name) {
                            task.abort();
                        }
                        let _ = tx.send(Event::Removed(name));
                    }
                }
                cmd = commands.recv() => {
                    let Some(cmd) = cmd else { break };
                    let (conn, tx) = (conn.clone(), tx.clone());
                    tokio::spawn(async move {
                        if let Err(e) = command(&conn, cmd, &tx).await {
                            eprintln!("Nublet: media command: {e}");
                        }
                    });
                }
                event = events.recv() => {
                    let Some(event) = event else { break };
                    if output.send(event).await.is_err() {
                        break;
                    }
                }
            }
        }
        for task in tasks.into_values() {
            task.abort();
        }
    })
}

/// Picks the player to show: a favourite among those playing, else the most recently changed.
pub fn choose<'a>(players: &'a HashMap<String, Player>, preferred: &str) -> Option<&'a Player> {
    let all: Vec<&Player> = players.values().collect();
    let playing: Vec<&Player> = all.iter().copied().filter(|p| p.playing()).collect();
    let pool = if playing.is_empty() { all } else { playing };
    let preferred = preferred.trim();
    if !preferred.is_empty() {
        if let Some(p) = pool.iter().find(|p| p.short_name().starts_with(preferred)) {
            return Some(p);
        }
    }
    pool.into_iter().max_by_key(|p| p.changed)
}

fn file_path(url: &str) -> Option<std::path::PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let mut bytes = Vec::with_capacity(rest.len());
    let raw = rest.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' {
            if let Some(b) = raw.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                bytes.push(b);
                i += 3;
                continue;
            }
        }
        bytes.push(raw[i]);
        i += 1;
    }
    use std::os::unix::ffi::OsStringExt;
    Some(std::path::PathBuf::from(std::ffi::OsString::from_vec(bytes)))
}

pub async fn load_art(url: String) -> Option<cosmic::iced::widget::image::Handle> {
    let bytes = if url.starts_with("file://") {
        let path = file_path(&url)?;
        tokio::fs::read(path).await.ok()?
    } else if url.starts_with("https://") || url.starts_with("http://") {
        let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(10)).build().ok()?;
        let response = client.get(&url).send().await.ok()?;
        if !response.status().is_success() {
            return None;
        }
        let bytes = response.bytes().await.ok()?;
        (bytes.len() <= MAX_ART_BYTES).then(|| bytes.to_vec())?
    } else {
        return None;
    };
    Some(cosmic::iced::widget::image::Handle::from_bytes(bytes))
}

pub async fn load_lyrics(url: String) -> Option<Vec<crate::parse::LyricLine>> {
    let path = file_path(&url)?;
    let lrc = path.with_extension("lrc");
    let text = tokio::fs::read(lrc).await.ok()?;
    let lines = crate::parse::parse_lrc(&String::from_utf8_lossy(&text));
    (!lines.is_empty()).then_some(lines)
}

pub fn format_time(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "0:00".into();
    }
    let s = seconds.floor() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}
