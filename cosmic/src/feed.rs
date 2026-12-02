//! Gmail and GitHub feeds. Ports of `gmail.js` and `github.js`.
//!
//! Gmail first tries GNOME Online Accounts over D-Bus (the extension's only path), which works
//! when goa-daemon is installed. COSMIC has no Online Accounts panel, so without it Nublet signs
//! in over IMAP with the address from settings and a Google app password kept in the keyring.

use std::collections::HashMap;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use zbus::zvariant::OwnedValue;

use crate::parse::{github_html_url, parse_fetch, parse_search, xoauth2};

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub uri: String,
}

/// Items, or a message to show instead.
pub type Outcome = Result<Vec<Item>, String>;

const MAX_MESSAGES: usize = 8;
const KEYRING_ATTR: (&str, &str) = ("nublet", "gmail-app-password");

// ---------- GitHub ----------

fn find_gh() -> Option<std::path::PathBuf> {
    let home = dirs::home_dir().unwrap_or_default();
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).map(|d| d.join("gh")).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .chain([
            "/home/linuxbrew/.linuxbrew/bin/gh".into(),
            "/usr/local/bin/gh".into(),
            home.join(".local/bin/gh"),
        ])
        .find(|p| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

pub async fn github() -> Outcome {
    let Some(gh) = find_gh() else {
        return Err("Install the GitHub CLI (gh) and run gh auth login.".into());
    };
    let output = tokio::process::Command::new(gh)
            .env_remove("WAYLAND_SOCKET")
            .env_remove("X_PRIVILEGED_WAYLAND_SOCKET")
        .args(["api", "notifications?per_page=15"])
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map_err(|e| format!("Couldn't load: {e}"))?;
    if !output.status.success() {
        return Err("gh could not reach GitHub. Run gh auth status in a terminal.".into());
    }
    let list: Value = serde_json::from_slice(&output.stdout).map_err(|e| format!("Couldn't load: {e}"))?;
    Ok(list
        .as_array()
        .into_iter()
        .flatten()
        .map(|n| Item {
            id: format!("{}:{}", n["id"].as_str().unwrap_or(""), n["updated_at"].as_str().unwrap_or("")),
            title: n["subject"]["title"].as_str().unwrap_or("Notification").to_string(),
            subtitle: format!(
                "{} · {}",
                n["repository"]["full_name"].as_str().unwrap_or(""),
                n["reason"].as_str().unwrap_or("").replace('_', " ")
            ),
            uri: github_html_url(n),
        })
        .collect())
}

// ---------- Gmail ----------

enum Login {
    OAuth { user: String, token: String, host: String },
    Password { user: String, password: String },
}

async fn goa_login() -> Option<Login> {
    let conn = zbus::Connection::session().await.ok()?;
    let manager = zbus::fdo::ObjectManagerProxy::builder(&conn)
        .destination("org.gnome.OnlineAccounts")
        .ok()?
        .path("/org/gnome/OnlineAccounts")
        .ok()?
        .build()
        .await
        .ok()?;
    let objects = manager.get_managed_objects().await.ok()?;
    let str_of = |map: &HashMap<String, OwnedValue>, key: &str| -> Option<String> {
        map.get(key).and_then(|v| String::try_from(v.try_clone().ok()?).ok()).filter(|s| !s.is_empty())
    };
    let bool_of = |map: &HashMap<String, OwnedValue>, key: &str| map.get(key).and_then(|v| bool::try_from(&**v).ok());
    for (path, interfaces) in objects {
        let ifaces: HashMap<String, HashMap<String, OwnedValue>> =
            interfaces.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        let (Some(account), Some(mail)) = (ifaces.get("org.gnome.OnlineAccounts.Account"), ifaces.get("org.gnome.OnlineAccounts.Mail")) else {
            continue;
        };
        if str_of(account, "ProviderType").as_deref() != Some("google") || bool_of(account, "MailDisabled") == Some(true) {
            continue;
        }
        let proxy = zbus::Proxy::new(&conn, "org.gnome.OnlineAccounts", path, "org.gnome.OnlineAccounts.OAuth2Based").await.ok()?;
        let (token, _expires): (String, i32) = proxy.call("GetAccessToken", &()).await.ok()?;
        return Some(Login::OAuth {
            user: str_of(mail, "ImapUserName").or_else(|| str_of(mail, "EmailAddress"))?,
            token,
            host: str_of(mail, "ImapHost").unwrap_or_else(|| "imap.gmail.com".into()),
        });
    }
    None
}

async fn keyring() -> Result<oo7::Keyring, String> {
    oo7::Keyring::new().await.map_err(|e| e.to_string())
}

pub async fn app_password() -> Option<String> {
    let keyring = keyring().await.ok()?;
    let _ = keyring.unlock().await;
    let items = keyring.search_items(&HashMap::from([KEYRING_ATTR])).await.ok()?;
    let secret = items.first()?.secret().await.ok()?;
    String::from_utf8(secret.as_bytes().to_vec()).ok()
}

pub async fn has_app_password() -> bool {
    app_password().await.is_some_and(|p| !p.is_empty())
}

pub async fn set_app_password(password: String) -> Result<(), String> {
    let keyring = keyring().await?;
    let _ = keyring.unlock().await;
    let attrs = HashMap::from([KEYRING_ATTR]);
    if password.is_empty() {
        return keyring.delete(&attrs).await.map_err(|e| e.to_string());
    }
    keyring
        .create_item("Nublet Gmail app password", &attrs, password.replace(' ', ""), true)
        .await
        .map_err(|e| e.to_string())
}

struct Imap {
    reader: BufReader<tokio::io::ReadHalf<tokio_rustls::client::TlsStream<tokio::net::TcpStream>>>,
    writer: tokio::io::WriteHalf<tokio_rustls::client::TlsStream<tokio::net::TcpStream>>,
    tag: u32,
}

impl Imap {
    async fn connect(host: &str) -> Result<Self, String> {
        let mut roots = tokio_rustls::rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config = tokio_rustls::rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(
            tokio_rustls::rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
        let connector = tokio_rustls::TlsConnector::from(std::sync::Arc::new(config));
        let name = tokio_rustls::rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|e| e.to_string())?;
        let tcp = tokio::net::TcpStream::connect((host, 993)).await.map_err(|e| e.to_string())?;
        let tls = connector.connect(name, tcp).await.map_err(|e| e.to_string())?;
        let (read, write) = tokio::io::split(tls);
        Ok(Self { reader: BufReader::new(read), writer: write, tag: 0 })
    }

    async fn read_line(&mut self) -> Result<String, String> {
        let mut line = Vec::new();
        let n = self.reader.read_until(b'\n', &mut line).await.map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("Gmail closed the connection".into());
        }
        while line.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
            line.pop();
        }
        Ok(String::from_utf8_lossy(&line).into_owned())
    }

    async fn write(&mut self, text: &str) -> Result<(), String> {
        self.writer.write_all(format!("{text}\r\n").as_bytes()).await.map_err(|e| e.to_string())
    }

    async fn command(&mut self, text: &str) -> Result<Vec<String>, String> {
        self.tag += 1;
        let tag = format!("N{}", self.tag);
        self.write(&format!("{tag} {text}")).await?;
        let mut lines = Vec::new();
        loop {
            let line = self.read_line().await?;
            if line.starts_with("+ ") || line == "+" {
                // A failed AUTHENTICATE sends its error as a challenge and waits for an empty reply.
                self.write("").await?;
            } else if let Some(rest) = line.strip_prefix(&format!("{tag} ")) {
                if !rest.starts_with("OK") {
                    return Err(format!("Gmail answered {rest}"));
                }
                return Ok(lines);
            } else {
                lines.push(line);
            }
        }
    }
}

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

pub async fn gmail(address: String) -> Outcome {
    let login = match goa_login().await {
        Some(login) => login,
        None => {
            let address = address.trim().to_string();
            match app_password().await.filter(|p| !p.is_empty()) {
                Some(password) if !address.is_empty() => Login::Password { user: address, password },
                _ => {
                    return Err("Add your Gmail address and an app password in Nublet's settings (the gear).".into())
                }
            }
        }
    };
    let host = match &login {
        Login::OAuth { host, .. } => host.clone(),
        Login::Password { .. } => "imap.gmail.com".into(),
    };
    let fetch = async {
        let mut imap = Imap::connect(&host).await?;
        imap.read_line().await?;
        match &login {
            Login::OAuth { user, token, .. } => imap.command(&format!("AUTHENTICATE XOAUTH2 {}", xoauth2(user, token))).await?,
            Login::Password { user, password } => imap.command(&format!("LOGIN {} {}", quote(user), quote(password))).await?,
        };
        imap.command("EXAMINE INBOX").await?;
        let mut uids = parse_search(&imap.command("UID SEARCH UNSEEN").await?);
        let skip = uids.len().saturating_sub(MAX_MESSAGES);
        uids.drain(..skip);
        if uids.is_empty() {
            let _ = imap.command("LOGOUT").await;
            return Ok::<_, String>(Vec::new());
        }
        let list: Vec<String> = uids.iter().map(u64::to_string).collect();
        let mut messages = parse_fetch(
            &imap
                .command(&format!("UID FETCH {} (X-GM-THRID BODY.PEEK[HEADER.FIELDS (SUBJECT FROM)])", list.join(",")))
                .await?,
        );
        let _ = imap.command("LOGOUT").await;
        messages.sort_by(|a, b| b.uid.cmp(&a.uid));
        Ok(messages
            .into_iter()
            .map(|m| Item {
                id: m.uid.to_string(),
                title: if m.subject.is_empty() { "(no subject)".into() } else { m.subject },
                subtitle: m.from,
                uri: format!("https://mail.google.com/mail/u/0/#inbox/{}", m.thread.unwrap_or_default()),
            })
            .collect())
    };
    match tokio::time::timeout(std::time::Duration::from_secs(30), fetch).await {
        Ok(Ok(items)) => Ok(items),
        Ok(Err(e)) => Err(format!("Couldn't load: {e}")),
        Err(_) => Err("Couldn't load: Gmail timed out".into()),
    }
}

pub fn open_uri(uri: &str) {
    if let Ok(mut child) = std::process::Command::new("xdg-open")
            .env_remove("WAYLAND_SOCKET")
            .env_remove("X_PRIVILEGED_WAYLAND_SOCKET")
        .arg(uri)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        std::thread::spawn(move || child.wait());
    }
}
