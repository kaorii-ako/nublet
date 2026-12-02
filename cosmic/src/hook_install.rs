//! Adds and removes Nublet's Claude Code hooks in ~/.claude/settings.json. Port of `hookInstall.js`.
//! The hook is this same binary run as `cosmic-applet-nublet hook <Event>`.

use serde_json::{json, Map, Value};
use std::path::PathBuf;

pub const EVENTS: [&str; 9] = [
    "SessionStart",
    "SessionEnd",
    "UserPromptSubmit",
    "PostToolUse",
    "PostToolUseFailure",
    "PermissionRequest",
    "Notification",
    "Stop",
    "StopFailure",
];
const MARKERS: [&str; 3] = ["nublet-claude-hook", "isle-claude-hook", "cosmic-applet-nublet"];

fn is_nublet_group(group: &Value) -> bool {
    group["hooks"].as_array().is_some_and(|hooks| {
        hooks.iter().any(|hook| {
            std::iter::once(&hook["command"])
                .chain(hook["args"].as_array().into_iter().flatten())
                .any(|part| {
                    let text = match part {
                        Value::String(s) => s.clone(),
                        Value::Null => String::new(),
                        other => other.to_string(),
                    };
                    MARKERS.iter().any(|m| text.contains(m))
                })
        })
    })
}

pub fn without_nublet_hooks(settings: &Value) -> Value {
    let mut next = if settings.is_object() { settings.clone() } else { json!({}) };
    if let Some(hooks) = next.get_mut("hooks").and_then(Value::as_object_mut) {
        let events: Vec<String> = hooks.keys().cloned().collect();
        for event in events {
            let kept: Vec<Value> = hooks[&event]
                .as_array()
                .map(|groups| groups.iter().filter(|g| !is_nublet_group(g)).cloned().collect())
                .unwrap_or_default();
            if kept.is_empty() {
                hooks.shift_remove(&event);
            } else {
                hooks[&event] = Value::Array(kept);
            }
        }
        if hooks.is_empty() {
            next.as_object_mut().unwrap().shift_remove("hooks");
        }
    }
    next
}

pub fn with_nublet_hooks(settings: &Value, binary: &str) -> Value {
    let mut next = without_nublet_hooks(settings);
    let root = next.as_object_mut().unwrap();
    let hooks = root.entry("hooks").or_insert_with(|| Value::Object(Map::new()));
    if !hooks.is_object() {
        *hooks = Value::Object(Map::new());
    }
    let hooks = hooks.as_object_mut().unwrap();
    for event in EVENTS {
        let groups = hooks.entry(event).or_insert_with(|| Value::Array(Vec::new()));
        if !groups.is_array() {
            *groups = Value::Array(Vec::new());
        }
        groups.as_array_mut().unwrap().push(json!({"hooks": [{
            "type": "command",
            "command": binary,
            "args": ["hook", event],
            "timeout": if event == "PermissionRequest" { 130 } else { 5 },
        }]}));
    }
    next
}

pub fn has_nublet_hooks(settings: &Value) -> bool {
    settings["hooks"]
        .as_object()
        .is_some_and(|hooks| hooks.values().any(|groups| groups.as_array().is_some_and(|g| g.iter().any(is_nublet_group))))
}

pub fn settings_path() -> PathBuf {
    dirs::home_dir().unwrap_or_default().join(".claude").join("settings.json")
}

pub fn read_settings() -> Result<Value, String> {
    let path = settings_path();
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(e.to_string()),
    }
}

pub fn write_settings(settings: &Value) -> Result<(), String> {
    let path = settings_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    if path.exists() {
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let backup = path.with_file_name(format!("settings.json.bak-nublet-{stamp}"));
        std::fs::copy(&path, backup).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    std::fs::write(&path, format!("{text}\n")).map_err(|e| e.to_string())
}

pub fn binary_path() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.to_str().map(String::from))
        .unwrap_or_else(|| "cosmic-applet-nublet".into())
}

/// Installed or removed, and what to show under the row.
pub fn status() -> (bool, String) {
    match read_settings() {
        Ok(settings) => {
            let installed = has_nublet_hooks(&settings);
            (installed, if installed { "Installed".into() } else { "Not installed".into() })
        }
        Err(e) => (false, format!("Can't read {}: {e}", settings_path().display())),
    }
}

pub fn toggle() -> Result<(), String> {
    let current = read_settings()?;
    let next = if has_nublet_hooks(&current) {
        without_nublet_hooks(&current)
    } else {
        with_nublet_hooks(&current, &binary_path())
    };
    write_settings(&next).map_err(|e| format!("Couldn't update {}: {e}", settings_path().display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_and_remove() {
        let user = json!({
            "model": "opus",
            "statusLine": {"type": "command", "command": "mine"},
            "hooks": {
                "SessionStart": [{"hooks": [{"type": "command", "command": "herdr session"}]}],
                "Stop": [{"hooks": [{"type": "command", "command": "python3", "args": ["/old/nublet-claude-hook.py", "Stop"]}]}],
            },
        });
        let bin = "/usr/bin/cosmic-applet-nublet";
        let installed = with_nublet_hooks(&user, bin);
        assert!(has_nublet_hooks(&installed) && !has_nublet_hooks(&json!({})));
        assert_eq!(installed["hooks"]["SessionStart"].as_array().unwrap().len(), 2);
        assert_eq!(installed["hooks"]["SessionStart"][0]["hooks"][0]["command"], "herdr session");
        assert_eq!(installed["hooks"]["Stop"].as_array().unwrap().len(), 1);
        assert_eq!(installed["hooks"]["Stop"][0]["hooks"][0]["command"], bin);
        assert_eq!(installed["hooks"]["PermissionRequest"][0]["hooks"][0]["timeout"], 130);
        assert_eq!(installed["model"], "opus");
        assert_eq!(installed["statusLine"]["command"], "mine");
        assert_eq!(with_nublet_hooks(&installed, bin), installed, "idempotent");
        let removed = without_nublet_hooks(&installed);
        assert!(!has_nublet_hooks(&removed));
        assert_eq!(removed["hooks"]["SessionStart"].as_array().unwrap().len(), 1);
        assert!(removed["hooks"].get("Stop").is_none());
        assert!(without_nublet_hooks(&json!({"hooks": {"Stop": user["hooks"]["Stop"].clone()}})).get("hooks").is_none());

        let gnome = json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "gjs", "args": ["-m", "/ext/nublet-claude-hook.js", "Stop"]}]}]}});
        assert!(has_nublet_hooks(&gnome));
        assert_eq!(with_nublet_hooks(&gnome, bin)["hooks"]["Stop"].as_array().unwrap().len(), 1, "replaces the GNOME hook");
        let legacy = json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "gjs", "args": ["-m", "/old/isle-claude-hook.js", "Stop"]}]}]}});
        assert!(has_nublet_hooks(&legacy));
    }

    #[test]
    fn keeps_key_order() {
        let text = r#"{"zeta":1,"alpha":2}"#;
        let value: Value = serde_json::from_str(text).unwrap();
        let out = serde_json::to_string(&with_nublet_hooks(&value, "x")).unwrap();
        assert!(out.starts_with(r#"{"zeta":1,"alpha":2,"hooks""#), "{out}");
    }
}
