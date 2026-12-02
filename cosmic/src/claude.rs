//! Claude Code session state from the hook's files, permission answers and terminal focus.
//! Port of `claude.js`. Watches $XDG_RUNTIME_DIR/nublet-claude with inotify, no polling.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use cosmic::iced::futures::{SinkExt, Stream};
use notify::{RecursiveMode, Watcher};
use serde_json::Value;

use crate::hook::state_dir;
use crate::parse::{focus_line, is_tile_id, tile_title};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum State {
    Idle,
    Working,
    Permission,
    Terminal,
    Done,
    Error,
}

impl State {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "idle" => Self::Idle,
            "working" => Self::Working,
            "permission" => Self::Permission,
            "terminal" => Self::Terminal,
            "done" => Self::Done,
            "error" => Self::Error,
            _ => return None,
        })
    }

    pub fn urgency(self) -> usize {
        match self {
            Self::Permission => 0,
            Self::Terminal => 1,
            Self::Error => 2,
            Self::Done => 3,
            Self::Working => 4,
            Self::Idle => 5,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tmux {
    pub socket: String,
    pub pane: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub id: String,
    pub state: State,
    pub project: String,
    pub title: String,
    pub tool: String,
    pub detail: String,
    pub updated: f64,
    pub request: Option<String>,
    pub can_always: bool,
    pub tile: Option<String>,
    pub tile_title: String,
    pub tmux: Option<Tmux>,
}

impl Session {
    pub fn name(&self) -> String {
        if self.tile_title.is_empty() {
            self.project.clone()
        } else {
            format!("{} · {}", self.tile_title, self.project)
        }
    }
}

fn tilework_workspace() -> PathBuf {
    dirs::config_dir().unwrap_or_default().join("agent-canvas").join("workspace.json")
}

fn tilework_status() -> PathBuf {
    state_dir().parent().map(Path::to_path_buf).unwrap_or_default().join("agent-canvas-status.jsonl")
}

fn is_session_file(name: &str) -> bool {
    name.ends_with(".json") && !name.contains(".tmp")
}

fn is_request_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_tmux_pane(s: &str) -> bool {
    s.len() > 1 && s.starts_with('%') && s[1..].bytes().all(|b| b.is_ascii_digit())
}

fn parse_session(bytes: &[u8], workspace: &Option<String>) -> Option<Session> {
    let s: Value = serde_json::from_slice(bytes).ok()?;
    let id = s["id"].as_str()?.to_string();
    let state = State::parse(s["state"].as_str()?)?;
    let string = |v: &Value, fallback: &str| match v {
        Value::Null => fallback.to_string(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let tile = s["tile"].as_str().filter(|t| is_tile_id(t)).map(String::from);
    let tile_title = match (&tile, workspace) {
        (Some(tile), Some(ws)) => tile_title(ws, tile),
        _ => String::new(),
    };
    let tmux = match (s["tmux"]["socket"].as_str(), s["tmux"]["pane"].as_str()) {
        (Some(socket), Some(pane)) if socket.starts_with('/') && is_tmux_pane(pane) => {
            Some(Tmux { socket: socket.into(), pane: pane.into() })
        }
        _ => None,
    };
    Some(Session {
        id,
        state,
        project: string(&s["project"], "claude"),
        title: s["title"].as_str().unwrap_or("").to_string(),
        tool: string(&s["tool"], ""),
        detail: string(&s["detail"], ""),
        updated: s["updated"].as_f64().unwrap_or(0.0),
        request: s["request"].as_str().filter(|r| is_request_id(r)).map(String::from),
        can_always: s["can_always"].as_bool() == Some(true),
        tile,
        tile_title,
        tmux,
    })
}

fn scan(dir: &Path) -> HashMap<String, Session> {
    let workspace = std::fs::read_to_string(tilework_workspace()).ok();
    let mut sessions = HashMap::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return sessions };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !is_session_file(&name) {
            continue;
        }
        if let Some(session) = std::fs::read(entry.path()).ok().and_then(|b| parse_session(&b, &workspace)) {
            sessions.insert(session.id.clone(), session);
        }
    }
    sessions
}

/// Streams the full session map every time the hook changes a file.
pub fn watch() -> impl Stream<Item = HashMap<String, Session>> {
    cosmic::iced::stream::channel(8, async move |mut output| {
        let dir = state_dir();
        if std::fs::create_dir_all(&dir).is_ok() {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
        let alive = dir.join("nublet.alive");
        let _ = std::fs::write(&alive, std::process::id().to_string());
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&alive, std::fs::Permissions::from_mode(0o600));
        }

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<()>();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            if event.is_ok() {
                let _ = tx.send(());
            }
        });
        let mut watcher = match watcher {
            Ok(w) => w,
            Err(e) => {
                eprintln!("Nublet: watching Claude sessions: {e}");
                return;
            }
        };
        if let Err(e) = watcher.watch(&dir, RecursiveMode::NonRecursive) {
            eprintln!("Nublet: watching Claude sessions: {e}");
        }

        let mut last = scan(&dir);
        let _ = output.send(last.clone()).await;
        while rx.recv().await.is_some() {
            // Coalesce the burst of events from one atomic write.
            tokio::time::sleep(Duration::from_millis(25)).await;
            while rx.try_recv().is_ok() {}
            let next = scan(&dir);
            if next != last {
                last = next.clone();
                if output.send(next).await.is_err() {
                    break;
                }
            }
        }
        drop(watcher);
    })
}

pub fn respond(request: &str, answer: &str) {
    if !is_request_id(request) || !["allow", "always", "deny", "terminal"].contains(&answer) {
        return;
    }
    let path = state_dir().join(format!("{request}.response"));
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&path);
    if let Err(e) = file.and_then(|mut f| f.write_all(answer.as_bytes())) {
        eprintln!("Nublet: answering Claude permission: {e}");
    }
}

pub fn focus(session: &Session) {
    crate::focus::request(session.project.clone(), session.tile.is_some());

    // Tilework zooms to the tile when its status file gets a Focus line. Only append to a file Tilework made.
    if let Some(tile) = &session.tile {
        let status = tilework_status();
        if status.exists() {
            use std::io::Write;
            match std::fs::OpenOptions::new().append(true).open(&status) {
                Ok(mut f) => {
                    let _ = f.write_all(focus_line(tile).as_bytes());
                }
                Err(e) => eprintln!("Nublet: focusing Tilework tile: {e}"),
            }
        }
    }

    if let Some(Tmux { socket, pane }) = &session.tmux {
        let spawned = std::process::Command::new("tmux")
            .env_remove("WAYLAND_SOCKET")
            .env_remove("X_PRIVILEGED_WAYLAND_SOCKET")
            .args(["-S", socket, "select-window", "-t", pane, ";", "select-pane", "-t", pane, ";", "switch-client", "-t", pane])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        match spawned {
            Ok(mut child) => {
                std::thread::spawn(move || child.wait());
            }
            Err(e) => eprintln!("Nublet: focusing tmux pane: {e}"),
        }
    }
}

pub fn cleanup() {
    let _ = std::fs::remove_file(state_dir().join("nublet.alive"));
}
