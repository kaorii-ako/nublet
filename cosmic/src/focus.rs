//! Raising a Claude session's terminal on COSMIC. GNOME Shell let the extension match windows by
//! PID; COSMIC's toplevel protocols carry only title and app id, so this matches the project name
//! in the title first, then falls back to a terminal window. Runs on its own Wayland connection,
//! the privileged one cosmic-panel hands applets when it does.

use std::os::fd::FromRawFd;
use std::sync::{Mutex, OnceLock};

use cosmic::cctk::{
    self,
    sctk::{
        self,
        reexports::{
            calloop::{self, channel, EventLoop},
            calloop_wayland_source::WaylandSource,
        },
        registry::{ProvidesRegistryState, RegistryState},
        seat::{Capability, SeatHandler, SeatState},
    },
    toplevel_info::{ToplevelInfoHandler, ToplevelInfoState},
    toplevel_management::{ToplevelManagerHandler, ToplevelManagerState},
    wayland_client::{self, globals::registry_queue_init, protocol::wl_seat, Connection, QueueHandle, WEnum},
};
use cosmic::cctk::cosmic_protocols::toplevel_management::v1::client::zcosmic_toplevel_manager_v1;
use cosmic::cctk::wayland_protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1;

const TERMINALS: [&str; 16] = [
    "com.system76.cosmicterm",
    "kitty",
    "alacritty",
    "org.wezfurlong.wezterm",
    "foot",
    "com.mitchellh.ghostty",
    "org.gnome.ptyxis",
    "org.gnome.console",
    "org.gnome.terminal",
    "org.kde.konsole",
    "com.gexperts.tilix",
    "terminator",
    "xterm",
    "dev.warp.warp",
    "tilework",
    "agent-canvas",
];

pub struct Request {
    pub project: String,
    pub tile: bool,
}

static SENDER: OnceLock<Mutex<Option<channel::Sender<Request>>>> = OnceLock::new();

/// Starts the toplevel watcher. Safe to call more than once.
pub fn start() {
    SENDER.get_or_init(|| {
        let (tx, rx) = channel::channel::<Request>();
        std::thread::Builder::new()
            .name("nublet-focus".into())
            .spawn(move || {
                if let Err(e) = run(rx) {
                    eprintln!("Nublet: window focus unavailable: {e}");
                }
            })
            .ok();
        Mutex::new(Some(tx))
    });
}

pub fn request(project: String, tile: bool) {
    start();
    if let Some(Some(tx)) = SENDER.get().map(|m| m.lock().unwrap().clone()) {
        let _ = tx.send(Request { project, tile });
    }
}

struct State {
    registry: RegistryState,
    seat_state: SeatState,
    seats: Vec<wl_seat::WlSeat>,
    info: ToplevelInfoState,
    manager: ToplevelManagerState,
    conn: Connection,
}

fn is_terminal(app_id: &str) -> bool {
    let id = app_id.to_lowercase();
    TERMINALS.iter().any(|t| id == *t || id.ends_with(&format!(".{t}"))) || id.contains("term")
}

impl State {
    fn focus(&mut self, request: Request) {
        let Some(seat) = self.seats.first() else { return };
        let toplevels: Vec<_> = self.info.toplevels().collect();
        let project = request.project.as_str();
        let titled = |t: &&&cctk::toplevel_info::ToplevelInfo| !project.is_empty() && t.title.contains(project);
        let terminal = |t: &&&cctk::toplevel_info::ToplevelInfo| is_terminal(&t.app_id);
        let canvas = |t: &&&cctk::toplevel_info::ToplevelInfo| {
            let id = t.app_id.to_lowercase();
            id.contains("tilework") || id.contains("agent-canvas")
        };
        let pick = toplevels
            .iter()
            .rev()
            .find(|t| request.tile && canvas(t))
            .or_else(|| toplevels.iter().rev().find(|t| titled(t) && terminal(t)))
            .or_else(|| toplevels.iter().rev().find(titled))
            .or_else(|| toplevels.iter().rev().find(terminal));
        if let Some(handle) = pick.and_then(|t| t.cosmic_toplevel.as_ref()) {
            self.manager.manager.activate(handle, seat);
            let _ = self.conn.flush();
        }
    }
}

fn connect() -> Result<Connection, String> {
    if let Some(fd) = std::env::var("X_PRIVILEGED_WAYLAND_SOCKET").ok().and_then(|fd| fd.parse::<i32>().ok()) {
        // SAFETY: cosmic-panel passes this socket to the applet for exactly this use.
        let stream = unsafe { std::os::unix::net::UnixStream::from_raw_fd(fd) };
        if let Ok(conn) = Connection::from_socket(stream) {
            return Ok(conn);
        }
    }
    // Not connect_to_env(): that would take WAYLAND_SOCKET, the panel's own socket the applet already uses.
    let display = std::env::var_os("WAYLAND_DISPLAY").ok_or("no WAYLAND_DISPLAY (add X-HostWaylandDisplay to the .desktop file)")?;
    let path = std::path::Path::new(&display);
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").ok_or("no XDG_RUNTIME_DIR")?).join(path)
    };
    let stream = std::os::unix::net::UnixStream::connect(path).map_err(|e| e.to_string())?;
    Connection::from_socket(stream).map_err(|e| e.to_string())
}

fn run(rx: channel::Channel<Request>) -> Result<(), String> {
    let conn = connect()?;
    let (globals, queue) = registry_queue_init::<State>(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let mut event_loop: EventLoop<State> = EventLoop::try_new().map_err(|e| e.to_string())?;
    WaylandSource::new(conn.clone(), queue)
        .insert(event_loop.handle())
        .map_err(|e| e.to_string())?;
    event_loop
        .handle()
        .insert_source(rx, |event, _, state: &mut State| {
            if let channel::Event::Msg(request) = event {
                state.focus(request);
            }
        })
        .map_err(|e| e.to_string())?;

    let registry = RegistryState::new(&globals);
    let seat_state = SeatState::new(&globals, &qh);
    let info = ToplevelInfoState::try_new(&registry, &qh).ok_or("no toplevel list (needs COSMIC's privileged socket)")?;
    let manager = ToplevelManagerState::try_new(&registry, &qh).ok_or("no toplevel manager")?;
    let seats = seat_state.seats().collect();
    let mut state = State { registry, seat_state, seats, info, manager, conn };
    loop {
        event_loop.dispatch(None, &mut state).map_err(|e| e.to_string())?;
    }
}

impl ProvidesRegistryState for State {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    sctk::registry_handlers!(SeatState);
}

impl SeatHandler for State {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        if !self.seats.contains(&seat) {
            self.seats.push(seat);
        }
    }
    fn new_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, _: Capability) {}
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, _: Capability) {}
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        self.seats.retain(|s| s != &seat);
    }
}

impl ToplevelInfoHandler for State {
    fn toplevel_info_state(&mut self) -> &mut ToplevelInfoState {
        &mut self.info
    }
    fn new_toplevel(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1) {}
    fn update_toplevel(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1) {}
    fn toplevel_closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1) {}
}

impl ToplevelManagerHandler for State {
    fn toplevel_manager_state(&mut self) -> &mut ToplevelManagerState {
        &mut self.manager
    }
    fn capabilities(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: Vec<WEnum<zcosmic_toplevel_manager_v1::ZcosmicToplelevelManagementCapabilitiesV1>>,
    ) {
    }
}

sctk::delegate_registry!(State);
sctk::delegate_seat!(State);
cctk::delegate_toplevel_info!(State);
cctk::delegate_toplevel_manager!(State);

#[allow(unused_imports)]
use calloop as _;
#[allow(unused_imports)]
use wayland_client as _;
