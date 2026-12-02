//! `cosmic-applet-nublet hook <Event>`: the Claude Code hook. Port of `nublet-claude-hook.js`.
//! Claude pipes the event JSON on stdin; session state goes to $XDG_RUNTIME_DIR/nublet-claude/<id>.json.
//! A PermissionRequest waits up to NUBLET_HOOK_WAIT seconds for Nublet's answer in <request>.response.

use serde_json::{json, Map, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Process names that count as a running Nublet. The kernel truncates comm to 15 bytes.
const NUBLET_COMMS: [&str; 2] = ["gnome-shell", "cosmic-applet-n"];

pub fn state_dir() -> PathBuf {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() })));
    runtime.join("nublet-claude")
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn read_text(path: impl AsRef<Path>) -> Option<String> {
    std::fs::read(path).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}

fn read_json(path: &Path) -> Map<String, Value> {
    read_text(path)
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| match v {
            Value::Object(m) => Some(m),
            _ => None,
        })
        .unwrap_or_default()
}

fn write_json(path: &Path, data: &Map<String, Value>) {
    let tmp = PathBuf::from(format!("{}.{}.tmp", path.display(), std::process::id()));
    if std::fs::write(&tmp, serde_json::to_vec(data).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

fn parent_of(pid: i64) -> i64 {
    read_text(format!("/proc/{pid}/stat"))
        .and_then(|stat| {
            let rest = &stat[stat.rfind(')')? + 1..];
            rest.split_whitespace().nth(1)?.parse().ok()
        })
        .unwrap_or(0)
}

fn comm_of(pid: i64) -> Option<String> {
    read_text(format!("/proc/{pid}/comm")).map(|c| c.trim().to_string())
}

fn ancestors(mut pid: i64) -> Vec<i64> {
    let mut chain = Vec::new();
    while pid > 1 && chain.len() < 64 {
        chain.push(pid);
        pid = parent_of(pid);
    }
    chain
}

fn claude_pid(chain: &[i64]) -> i64 {
    chain
        .iter()
        .copied()
        .find(|&pid| comm_of(pid).as_deref() == Some("claude"))
        .or_else(|| chain.first().copied())
        .unwrap_or(0)
}

fn run(argv: &[&str]) -> String {
    Command::new(argv[0])
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

fn tmux_info() -> (Value, Vec<i64>) {
    let (Ok(tmux), Ok(pane)) = (std::env::var("TMUX"), std::env::var("TMUX_PANE")) else {
        return (Value::Null, Vec::new());
    };
    if tmux.is_empty() || pane.is_empty() {
        return (Value::Null, Vec::new());
    }
    let socket = tmux.split(',').next().unwrap_or("").to_string();
    let session = run(&["tmux", "-S", &socket, "display-message", "-p", "-t", &pane, "#{session_name}"]).trim().to_string();
    let clients = if session.is_empty() {
        Vec::new()
    } else {
        run(&["tmux", "-S", &socket, "list-clients", "-t", &session, "-F", "#{client_pid}"])
            .split_whitespace()
            .filter_map(|p| p.parse::<i64>().ok())
            .flat_map(ancestors)
            .collect()
    };
    (json!({"socket": socket, "pane": pane}), clients)
}

fn truncate(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

fn summarize(input: &Value) -> String {
    if !input.is_object() {
        return String::new();
    }
    for key in ["command", "file_path", "url", "pattern", "path", "prompt"] {
        if let Some(s) = input[key].as_str() {
            return truncate(s, 400);
        }
    }
    truncate(&input.to_string(), 400)
}

fn first_line(text: Option<&str>) -> String {
    truncate(text.unwrap_or("").trim().split('\n').next().unwrap_or(""), 120)
}

fn sweep_dead(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.ends_with(".json") {
            continue;
        }
        let path = dir.join(&*name);
        if let Some(pid) = read_json(&path).get("claude_pid").and_then(Value::as_i64) {
            if pid > 1 && !Path::new(&format!("/proc/{pid}")).exists() {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

fn nublet_alive(dir: &Path) -> bool {
    read_text(dir.join("nublet.alive"))
        .and_then(|t| t.trim().parse::<i64>().ok())
        .filter(|&pid| pid > 0)
        .and_then(comm_of)
        .is_some_and(|comm| NUBLET_COMMS.contains(&comm.as_str()))
}

fn wait_for_response(dir: &Path, request: &str, wait: f64) -> Option<String> {
    let path = dir.join(format!("{request}.response"));
    let deadline = Instant::now() + Duration::from_secs_f64(wait.max(0.0));
    while Instant::now() < deadline {
        if let Some(answer) = read_text(&path) {
            let _ = std::fs::remove_file(&path);
            return Some(answer.trim().to_string());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    None
}

fn decide(answer: Option<&str>, data: &Value) -> Option<Value> {
    match answer {
        Some(a @ ("allow" | "always")) => {
            let mut decision = json!({"behavior": "allow"});
            if let Some(suggestions) = data["permission_suggestions"].as_array() {
                if a == "always" && !suggestions.is_empty() {
                    decision["updatedPermissions"] = Value::Array(suggestions.clone());
                }
            }
            Some(decision)
        }
        Some("deny") => Some(json!({"behavior": "deny", "message": "The user denied this from Nublet."})),
        _ => None,
    }
}

fn valid_session_id(id: &str) -> bool {
    (1..=128).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub fn main(event: &str) {
    let mut input = String::new();
    if std::io::stdin().read_to_string(&mut input).is_err() {
        return;
    }
    let Ok(data) = serde_json::from_str::<Value>(&input) else { return };
    let Some(session_id) = data["session_id"].as_str().filter(|s| valid_session_id(s)) else { return };

    let dir = state_dir();
    if std::fs::create_dir_all(&dir).is_ok() {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    let path = dir.join(format!("{session_id}.json"));

    if event == "SessionEnd" {
        let _ = std::fs::remove_file(&path);
        return;
    }
    if event == "SessionStart" || event == "UserPromptSubmit" {
        sweep_dead(&dir);
    }

    let mut chain = ancestors(std::process::id() as i64);
    if !chain.is_empty() {
        chain.remove(0);
    }
    let (tmux, client_chain) = tmux_info();
    let mut state = read_json(&path);
    let cwd = data["cwd"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| state.get("cwd").and_then(Value::as_str))
        .unwrap_or("")
        .to_string();
    let project = Path::new(cwd.trim_end_matches('/'))
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "claude".into());
    let pids: Vec<i64> = chain.iter().chain(client_chain.iter()).copied().collect();
    state.insert("id".into(), json!(session_id));
    state.insert("cwd".into(), json!(cwd));
    state.insert("project".into(), json!(project));
    state.insert("claude_pid".into(), json!(claude_pid(&chain)));
    state.insert("pids".into(), json!(pids));
    state.insert("tmux".into(), tmux);
    state.insert("updated".into(), json!(now()));
    if let Some(title) = data["session_title"].as_str().filter(|t| !t.is_empty()) {
        state.insert("title".into(), json!(title));
    }
    if let Ok(tile) = std::env::var("AGENT_CANVAS_TILE_ID") {
        if crate::parse::is_tile_id(&tile) {
            state.insert("tile".into(), json!(tile));
        }
    }

    let set = |state: &mut Map<String, Value>, s: &str, detail: String| {
        state.insert("state".into(), json!(s));
        state.insert("detail".into(), json!(detail));
    };

    match event {
        "SessionStart" => set(&mut state, "idle", String::new()),
        "UserPromptSubmit" | "PostToolUse" | "PostToolUseFailure" => set(&mut state, "working", String::new()),
        "Stop" => set(&mut state, "done", first_line(data["last_assistant_message"].as_str())),
        "StopFailure" => set(&mut state, "error", "Stopped with an error".into()),
        "Notification" => {
            if data["notification_type"].as_str() != Some("permission_prompt")
                || state.get("state").and_then(Value::as_str) == Some("permission")
            {
                return;
            }
            set(&mut state, "terminal", first_line(data["message"].as_str()));
        }
        "PermissionRequest" if !nublet_alive(&dir) => {
            state.insert("tool".into(), json!(data["tool_name"].as_str().filter(|t| !t.is_empty()).unwrap_or("Tool")));
            set(&mut state, "terminal", summarize(&data["tool_input"]));
        }
        "PermissionRequest" => {
            let wait: f64 = std::env::var("NUBLET_HOOK_WAIT").ok().and_then(|w| w.parse().ok()).unwrap_or(120.0);
            let request = uuid::Uuid::new_v4().simple().to_string();
            state.insert("tool".into(), json!(data["tool_name"].as_str().filter(|t| !t.is_empty()).unwrap_or("Tool")));
            set(&mut state, "permission", summarize(&data["tool_input"]));
            state.insert(
                "can_always".into(),
                json!(data["permission_suggestions"].as_array().is_some_and(|s| !s.is_empty())),
            );
            state.insert("request".into(), json!(request));
            state.insert("deadline".into(), json!(now() + wait));
            write_json(&path, &state);

            let answer = wait_for_response(&dir, &request, wait);
            let decision = decide(answer.as_deref(), &data);
            state.remove("request");
            state.remove("deadline");
            state.insert("updated".into(), json!(now()));
            state.insert("state".into(), json!(if decision.is_some() { "working" } else { "terminal" }));
            write_json(&path, &state);
            if let Some(decision) = decision {
                println!(
                    "{}",
                    json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": decision}})
                );
            }
            return;
        }
        _ => return,
    }
    write_json(&path, &state);
}
