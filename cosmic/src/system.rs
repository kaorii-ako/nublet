//! Volume, headphones battery, and the mic and camera dots. Port of `system.js`.
//!
//! GNOME let the extension take over the volume OSD in-process. On COSMIC the volume comes from
//! PulseAudio (pipewire-pulse) change events, the mic from running capture streams, the camera
//! from open /dev/video* nodes (inotify, then a /proc look), headphones from UPower. All of it is
//! event driven; nothing polls.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use cosmic::iced::futures::{SinkExt, Stream, StreamExt};
use tokio::sync::mpsc::UnboundedSender;

#[derive(Clone, Debug)]
pub enum Event {
    Volume { icon: &'static str, percent: u32, fraction: f32 },
    Microphone(bool),
    Camera(bool),
    Headphones { model: String, percent: u32 },
}

const SKIPPED_RECORDERS: [&str; 2] = ["org.gnome.VolumeControl", "org.PulseAudio.pavucontrol"];
const AUDIO_KINDS: [u32; 4] = [17, 18, 19, 21];

pub fn watch() -> impl Stream<Item = Event> {
    cosmic::iced::stream::channel(16, async move |mut output| {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Event>();

        let pulse_tx = tx.clone();
        std::thread::Builder::new()
            .name("nublet-pulse".into())
            .spawn(move || loop {
                pulse(&pulse_tx);
                if pulse_tx.is_closed() {
                    break;
                }
                std::thread::sleep(Duration::from_secs(3));
            })
            .ok();

        let camera_tx = tx.clone();
        std::thread::Builder::new().name("nublet-camera".into()).spawn(move || camera(&camera_tx)).ok();

        let upower_tx = tx.clone();
        tokio::spawn(async move {
            if let Err(e) = upower(upower_tx).await {
                eprintln!("Nublet: UPower: {e}");
            }
        });
        drop(tx);

        while let Some(event) = rx.recv().await {
            if output.send(event).await.is_err() {
                break;
            }
        }
    })
}

// ---------- PulseAudio: volume and microphone ----------

fn volume_icon(fraction: f32, muted: bool) -> &'static str {
    if muted || fraction <= 0.0 {
        "audio-volume-muted-symbolic"
    } else if fraction < 0.34 {
        "audio-volume-low-symbolic"
    } else if fraction < 0.67 {
        "audio-volume-medium-symbolic"
    } else if fraction <= 1.0 {
        "audio-volume-high-symbolic"
    } else {
        "audio-volume-overamplified-symbolic"
    }
}

fn pulse(tx: &UnboundedSender<Event>) {
    use libpulse_binding as pa;
    use pa::callbacks::ListResult;
    use pa::context::subscribe::{Facility, InterestMaskSet};
    use pa::context::{Context, FlagSet, State};
    use pa::mainloop::standard::{IterateResult, Mainloop};

    let Some(mainloop) = Mainloop::new() else { return };
    let mainloop = Rc::new(RefCell::new(mainloop));
    let Some(context) = Context::new(&*mainloop.borrow(), "Nublet") else { return };
    let context = Rc::new(RefCell::new(context));
    if context.borrow_mut().connect(None, FlagSet::NOFLAGS, None).is_err() {
        return;
    }
    loop {
        match mainloop.borrow_mut().iterate(true) {
            IterateResult::Success(_) => {}
            _ => return,
        }
        match context.borrow().get_state() {
            State::Ready => break,
            State::Failed | State::Terminated => return,
            _ => {}
        }
    }

    let sink_dirty = Rc::new(Cell::new(true));
    let mic_dirty = Rc::new(Cell::new(true));
    {
        let (sink_dirty, mic_dirty) = (sink_dirty.clone(), mic_dirty.clone());
        context.borrow_mut().set_subscribe_callback(Some(Box::new(move |facility, _op, _index| match facility {
            Some(Facility::Sink) | Some(Facility::Server) => sink_dirty.set(true),
            Some(Facility::Source) | Some(Facility::SourceOutput) => mic_dirty.set(true),
            _ => {}
        })));
    }
    context.borrow_mut().subscribe(
        InterestMaskSet::SINK | InterestMaskSet::SERVER | InterestMaskSet::SOURCE | InterestMaskSet::SOURCE_OUTPUT,
        |_| {},
    );

    // (sink name, volume, muted) last seen; the first reading only sets the baseline.
    let last: Rc<RefCell<Option<(String, u32, bool)>>> = Rc::new(RefCell::new(None));
    let last_mic: Rc<Cell<Option<bool>>> = Rc::new(Cell::new(None));

    loop {
        if sink_dirty.replace(false) {
            let ctx = context.clone();
            let last = last.clone();
            let tx = tx.clone();
            context.borrow().introspect().get_server_info(move |info| {
                let Some(name) = info.default_sink_name.as_ref().map(|n| n.to_string()) else { return };
                let last = last.clone();
                let tx = tx.clone();
                let sink = name.clone();
                ctx.borrow().introspect().get_sink_info_by_name(&name, move |result| {
                    let ListResult::Item(info) = result else { return };
                    let volume = info.volume.avg().0;
                    let muted = info.mute;
                    let mut last = last.borrow_mut();
                    let changed = match &*last {
                        Some((name, v, m)) if *name == sink => *v != volume || *m != muted,
                        _ => false,
                    };
                    *last = Some((sink.clone(), volume, muted));
                    if changed {
                        let fraction = volume as f32 / pa::volume::Volume::NORMAL.0 as f32;
                        let shown = if muted { 0.0 } else { fraction };
                        let _ = tx.send(Event::Volume {
                            icon: volume_icon(fraction, muted),
                            percent: (shown * 100.0).round() as u32,
                            // Like GNOME's OSD: past 100% the bar's scale stretches to 150%.
                            fraction: (shown / if fraction > 1.0 { 1.5 } else { 1.0 }).clamp(0.0, 1.0),
                        });
                    }
                });
            });
        }
        if mic_dirty.replace(false) {
            let ctx = context.clone();
            let tx = tx.clone();
            let last_mic = last_mic.clone();
            let running = Rc::new(Cell::new(false));
            let running_in = running.clone();
            context.borrow().introspect().get_source_info_list(move |result| match result {
                ListResult::Item(source) => {
                    if source.monitor_of_sink.is_none() && source.state == pa::def::SourceState::Running {
                        running_in.set(true);
                    }
                }
                ListResult::End | ListResult::Error => {
                    let running = running.get();
                    let recording = Rc::new(Cell::new(false));
                    let recording_in = recording.clone();
                    let tx = tx.clone();
                    let last_mic = last_mic.clone();
                    ctx.borrow().introspect().get_source_output_info_list(move |result| match result {
                        ListResult::Item(output) => {
                            let app = output.proplist.get_str("application.id").unwrap_or_default();
                            if !SKIPPED_RECORDERS.contains(&app.as_str()) {
                                recording_in.set(true);
                            }
                        }
                        ListResult::End | ListResult::Error => {
                            let active = running && recording.get();
                            if last_mic.get() != Some(active) {
                                last_mic.set(Some(active));
                                let _ = tx.send(Event::Microphone(active));
                            }
                        }
                    });
                }
            });
        }
        match mainloop.borrow_mut().iterate(true) {
            IterateResult::Success(_) => {}
            _ => return,
        }
        if !matches!(context.borrow().get_state(), State::Ready) || tx.is_closed() {
            return;
        }
    }
}

// ---------- Camera ----------

fn video_nodes() -> Vec<std::path::PathBuf> {
    std::fs::read_dir("/dev")
        .map(|d| {
            d.flatten()
                .map(|e| e.path())
                .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("video")))
                .collect()
        })
        .unwrap_or_default()
}

/// Is any process other than this one holding a /dev/video* node open?
fn camera_in_use() -> bool {
    let own = std::process::id().to_string();
    let Ok(procs) = std::fs::read_dir("/proc") else { return false };
    for entry in procs.flatten() {
        let name = entry.file_name();
        let pid = name.to_string_lossy();
        if !pid.bytes().all(|b| b.is_ascii_digit()) || pid == own {
            continue;
        }
        let Ok(fds) = std::fs::read_dir(entry.path().join("fd")) else { continue };
        for fd in fds.flatten() {
            if std::fs::read_link(fd.path()).is_ok_and(|t| t.to_string_lossy().starts_with("/dev/video")) {
                return true;
            }
        }
    }
    false
}

fn camera(tx: &UnboundedSender<Event>) {
    use inotify::{Inotify, WatchMask};
    let Ok(mut inotify) = Inotify::init() else { return };
    let _ = inotify.watches().add("/dev", WatchMask::CREATE | WatchMask::DELETE);
    let mut watched = HashSet::new();
    let mut add_nodes = |inotify: &mut Inotify| {
        for node in video_nodes() {
            if watched.insert(node.clone()) {
                let _ = inotify.watches().add(&node, WatchMask::OPEN | WatchMask::CLOSE);
            }
        }
    };
    add_nodes(&mut inotify);
    let mut last = camera_in_use();
    let _ = tx.send(Event::Camera(last));
    let mut buffer = [0u8; 4096];
    loop {
        match inotify.read_events_blocking(&mut buffer) {
            Ok(events) => {
                let mut rescan_nodes = false;
                for event in events {
                    if event.name.is_some_and(|n| n.to_string_lossy().starts_with("video")) {
                        rescan_nodes = true;
                    }
                }
                if rescan_nodes {
                    add_nodes(&mut inotify);
                }
            }
            Err(_) => return,
        }
        // Opens and closes come in bursts while an app negotiates formats.
        std::thread::sleep(Duration::from_millis(300));
        let _ = inotify.read_events(&mut buffer);
        let now = camera_in_use();
        if now != last {
            last = now;
            if tx.send(Event::Camera(now)).is_err() {
                return;
            }
        }
    }
}

// ---------- UPower: headphones ----------

async fn upower(tx: UnboundedSender<Event>) -> zbus::Result<()> {
    let conn = zbus::Connection::system().await?;
    let upower = zbus::Proxy::new(&conn, "org.freedesktop.UPower", "/org/freedesktop/UPower", "org.freedesktop.UPower").await?;
    let mut added = upower.receive_signal("DeviceAdded").await?;
    while let Some(message) = added.next().await {
        let Ok(path) = message.body().deserialize::<zbus::zvariant::OwnedObjectPath>() else { continue };
        let conn = conn.clone();
        let tx = tx.clone();
        tokio::spawn(async move {
            let _ = watch_device(conn, path, tx).await;
        });
    }
    Ok(())
}

async fn watch_device(
    conn: zbus::Connection,
    path: zbus::zvariant::OwnedObjectPath,
    tx: UnboundedSender<Event>,
) -> zbus::Result<()> {
    let device = zbus::Proxy::new(&conn, "org.freedesktop.UPower", path, "org.freedesktop.UPower.Device").await?;
    let kind: u32 = device.get_property("Type").await.unwrap_or(0);
    if !AUDIO_KINDS.contains(&kind) {
        return Ok(());
    }
    let announce = |percentage: f64, model: String| {
        if percentage <= 0.0 {
            return false;
        }
        let model = if model.is_empty() { "Headphones".to_string() } else { model };
        let _ = tx.send(Event::Headphones { model, percent: percentage.round() as u32 });
        true
    };
    let model: String = device.get_property("Model").await.unwrap_or_default();
    if announce(device.get_property("Percentage").await.unwrap_or(0.0), model.clone()) {
        return Ok(());
    }
    // Bluetooth headsets report their battery a moment after connecting.
    let mut changes = device.receive_property_changed::<f64>("Percentage").await;
    let wait = async {
        while let Some(change) = changes.next().await {
            if let Ok(percentage) = change.get().await {
                if announce(percentage, model.clone()) {
                    return;
                }
            }
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(60), wait).await;
    Ok(())
}
