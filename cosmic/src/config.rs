//! Settings, stored as JSON in ~/.config/nublet/cosmic.json. Mirrors the GSettings schema of
//! the GNOME extension, plus the few things COSMIC has no system service for (weather city,
//! calendar feeds, a Gmail address for app-password sign-in).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const WIDGETS: [(&str, &str, &str); 9] = [
    ("claude", "Claude sessions", "Agent status, approve or deny permissions"),
    ("stats", "System stats", "CPU, GPU, memory, NVMe and network"),
    ("media", "Media", "Now playing, with album art and controls"),
    ("timer", "Timer", "Countdown shown in the pill while it runs"),
    ("clipboard", "Clipboard history", "Last 20 copied texts, kept in memory only"),
    ("weather", "Weather", "For the city set below"),
    ("calendar", "Calendar", "Today and tomorrow from your calendar feeds"),
    ("gmail", "Gmail", "Unread inbox mail"),
    ("github", "GitHub", "Notifications through the gh command"),
];

pub const PRESETS: [(&str, &str); 2] = [("dev", "Dev"), ("life", "Life")];

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Config {
    pub preset: String,
    pub dev_widgets: Vec<String>,
    pub life_widgets: Vec<String>,
    pub lyrics: bool,
    pub preferred_player: String,
    pub gpu_pci: String,
    pub motion_speed: i32,
    pub motion_bounce: i32,
    pub font_family: String,
    pub weather_city: String,
    pub fahrenheit: bool,
    pub calendar_feeds: Vec<String>,
    pub gmail_address: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            preset: "dev".into(),
            dev_widgets: strings(&["claude", "stats", "media", "timer", "clipboard", "weather", "gmail", "github"]),
            life_widgets: strings(&["media", "weather", "calendar", "claude", "gmail"]),
            lyrics: false,
            preferred_player: String::new(),
            gpu_pci: String::new(),
            motion_speed: 100,
            motion_bounce: 20,
            font_family: String::new(),
            weather_city: String::new(),
            fahrenheit: false,
            calendar_feeds: Vec::new(),
            gmail_address: String::new(),
        }
    }
}

fn path() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("nublet").join("cosmic.json")
}

impl Config {
    pub fn load() -> Self {
        let mut config: Config = std::fs::read(path())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        config.motion_speed = config.motion_speed.clamp(50, 200);
        config.motion_bounce = config.motion_bounce.clamp(0, 40);
        if !PRESETS.iter().any(|(id, _)| *id == config.preset) {
            config.preset = "dev".into();
        }
        config
    }

    pub fn save(&self) {
        let path = path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = path.with_extension("json.tmp");
        if let Ok(text) = serde_json::to_vec_pretty(self) {
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
    }

    pub fn preset_widgets(&self) -> Vec<&'static str> {
        let ids = if self.preset == "life" { &self.life_widgets } else { &self.dev_widgets };
        ids.iter()
            .filter_map(|id| WIDGETS.iter().find(|(w, _, _)| w == id).map(|(w, _, _)| *w))
            .collect()
    }

    pub fn widgets_mut(&mut self, preset: &str) -> &mut Vec<String> {
        if preset == "life" { &mut self.life_widgets } else { &mut self.dev_widgets }
    }

    /// Turns a tab on or off in a preset, keeping the canonical order like the GNOME prefs.
    pub fn toggle_widget(&mut self, preset: &str, id: &str, on: bool) {
        let current = self.widgets_mut(preset).clone();
        if on == current.iter().any(|w| w == id) {
            return;
        }
        let next: Vec<String> = if on {
            WIDGETS
                .iter()
                .map(|(w, _, _)| *w)
                .filter(|w| *w == id || current.iter().any(|c| c == w))
                .map(String::from)
                .collect()
        } else {
            current.into_iter().filter(|w| w != id).collect()
        };
        *self.widgets_mut(preset) = next;
    }
}
