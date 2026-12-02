//! Clipboard history, kept in memory only. Port of `clipboard.js`.
//!
//! GNOME Shell sees every clipboard change in-process. A COSMIC applet can't, so this runs
//! `wl-paste --watch` (wl-clipboard), which uses the data-control protocol; COSMIC enables it
//! when cosmic-comp runs with COSMIC_DATA_CONTROL_ENABLED=1. Each change runs
//! `cosmic-applet-nublet clip-emit`, which skips password-manager copies and prints one JSON line.

use std::io::{Read, Write};

use cosmic::iced::futures::{SinkExt, Stream};
use tokio::io::AsyncBufReadExt;

pub const LIMIT: usize = 20;
pub const MAX_CHARS: usize = 10000;
const SECRET_HINT: &str = "x-kde-passwordManagerHint";

#[derive(Clone, Debug)]
pub enum Event {
    Copied(String),
    Unavailable(String),
}

/// `clip-emit`: wl-paste pipes the new clipboard text on stdin.
pub fn emit() {
    let types = std::process::Command::new("wl-paste")
        .arg("--list-types")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let mut bytes = Vec::new();
    let _ = std::io::stdin().take((MAX_CHARS * 4 + 4) as u64).read_to_end(&mut bytes);
    if types.lines().any(|t| t.trim() == SECRET_HINT) {
        return;
    }
    let Ok(text) = String::from_utf8(bytes) else { return };
    if text.trim().is_empty() || text.chars().count() > MAX_CHARS {
        return;
    }
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{}", serde_json::Value::from(text));
    let _ = out.flush();
}

pub fn watch() -> impl Stream<Item = Event> {
    cosmic::iced::stream::channel(8, async move |mut output| {
        let exe = crate::hook_install::binary_path();
        let child = tokio::process::Command::new("wl-paste")
            .env_remove("WAYLAND_SOCKET")
            .env_remove("X_PRIVILEGED_WAYLAND_SOCKET")
            .args(["--no-newline", "--type", "text", "--watch", &exe, "clip-emit"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn();
        let mut child = match child {
            Ok(child) => child,
            Err(_) => {
                let _ = output
                    .send(Event::Unavailable("Install wl-clipboard to keep clipboard history.".into()))
                    .await;
                std::future::pending::<()>().await;
                return;
            }
        };
        let mut lines = tokio::io::BufReader::new(child.stdout.take().unwrap()).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Ok(text) = serde_json::from_str::<String>(&line) {
                if output.send(Event::Copied(text)).await.is_err() {
                    return;
                }
            }
        }
        let mut stderr = String::new();
        if let Some(mut err) = child.stderr.take() {
            use tokio::io::AsyncReadExt;
            let _ = err.read_to_string(&mut stderr).await;
        }
        let _ = child.wait().await;
        let message = if stderr.contains("data-control") || stderr.contains("not supported") {
            "Clipboard history needs data-control. Set COSMIC_DATA_CONTROL_ENABLED=1 for cosmic-comp and log in again."
        } else {
            "Clipboard history stopped. wl-paste --watch exited."
        };
        let _ = output.send(Event::Unavailable(message.into())).await;
        std::future::pending::<()>().await;
    })
}
