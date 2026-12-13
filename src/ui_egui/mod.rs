//! An experimental egui-based desktop UI (feature `egui-ui`).
//!
//! It reuses everything behind [`crate::ui_session_interface`] — the session,
//! login, and IO loop are the same code the Flutter and Sciter UIs drive — and
//! only replaces the window/widget layer: a home page for connecting and a
//! remote page that shows the peer's video and forwards local input.
//!
//! Not implemented yet: the remote cursor overlay, display switching, file
//! transfer, port forwarding, RDP, terminal, and voice call UIs.

mod handler;
mod view;

use std::{
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex, RwLock,
    },
    time::Duration,
};

use hbb_common::{log, rendezvous_proto::ConnType};

use crate::ui_session_interface::{io_loop, Session};

use handler::{DialogRequest, EguiHandler, UiState};

enum Page {
    Home,
    Settings,
    Remote,
}

impl Page {
    fn is_remote(&self) -> bool {
        matches!(self, Page::Remote)
    }
}

/// What the command line asked for before the window opened.
enum InitialArgs {
    None,
    Connect {
        id: String,
        conn_type: ConnType,
        password: String,
        extra: Vec<String>,
    },
    Unsupported(String),
}

/// Entry point, called from `main` like [`crate::ui::start`].
pub fn start(args: &mut [String]) {
    let initial = parse_connect_args(args);
    let state = Arc::new(Mutex::new(UiState::default()));
    let handler = EguiHandler {
        state: state.clone(),
    };

    // The local ID lives in the in-process server's config; poll it off the UI
    // thread so a slow IPC answer never stalls a frame.
    let stop: Arc<AtomicBool> = state.lock().unwrap().stop_poll.clone();
    let poll_state = state.clone();
    let stop_for_main = stop.clone();
    std::thread::spawn(move || poll_local_id(stop, poll_state));

    let mut app = EguiApp::new(state, handler);
    match initial {
        InitialArgs::Connect {
            id,
            conn_type,
            password,
            extra,
        } => app.begin_connect(id, conn_type, password, extra),
        InitialArgs::Unsupported(cmd) => {
            log::warn!("`{cmd}` is not supported by the egui UI yet");
            app.state.lock().unwrap().dialogs.push_back(DialogRequest {
                msgtype: "error".to_string(),
                title: "Not supported".to_string(),
                text: format!("{cmd} is not supported by the egui UI yet."),
                link: String::new(),
            });
        }
        InitialArgs::None => {}
    }

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(crate::get_app_name())
            .with_inner_size(egui::vec2(900.0, 650.0)),
        ..Default::default()
    };
    if let Err(err) = eframe::run_native(
        &crate::get_app_name(),
        native_options,
        Box::new(move |_cc| Ok(Box::new(app))),
    ) {
        log::error!("egui UI failed: {err}");
    }
    stop_for_main.store(true, Ordering::Relaxed);
}

fn parse_connect_args(args: &[String]) -> InitialArgs {
    // `--play <file>` connects to the ID named after the file, exactly like
    // the Sciter UI does.
    let mut iter = args.iter();
    let Some(cmd) = iter.next() else {
        return InitialArgs::None;
    };
    let conn_type = match cmd.as_str() {
        "--connect" | "--play" => ConnType::DEFAULT_CONN,
        "--view-camera" => ConnType::VIEW_CAMERA,
        "--file-transfer" => ConnType::FILE_TRANSFER,
        "--port-forward" => ConnType::PORT_FORWARD,
        "--rdp" => ConnType::RDP,
        "--terminal" | "--terminal-admin" => ConnType::TERMINAL,
        _ => return InitialArgs::None,
    };
    // The egui UI only renders video sessions for now.
    if !matches!(conn_type, ConnType::DEFAULT_CONN | ConnType::VIEW_CAMERA) {
        return InitialArgs::Unsupported(cmd.clone());
    }
    let Some(id) = iter.next() else {
        return InitialArgs::None;
    };
    let id = if cmd == "--play" {
        std::path::Path::new(id)
            .file_stem()
            .map_or_else(|| String::new(), |stem| stem.to_string_lossy().into_owned())
    } else {
        id.clone()
    };
    let mut password = String::new();
    let mut extra = Vec::new();
    for arg in iter {
        if password.is_empty() && !arg.starts_with("--") {
            password = arg.clone();
        } else {
            extra.push(arg.clone());
        }
    }
    InitialArgs::Connect {
        id,
        conn_type,
        password,
        extra,
    }
}

fn poll_local_id(stop: Arc<AtomicBool>, state: Arc<Mutex<UiState>>) {
    let mut last = String::new();
    while !stop.load(Ordering::Relaxed) {
        let id = crate::ipc::get_id();
        if id != last {
            last = id.clone();
            state.lock().unwrap().local_id = id;
            if let Some(ctx) = state.lock().unwrap().ctx.as_ref() {
                ctx.request_repaint();
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

pub struct EguiApp {
    pub state: Arc<Mutex<UiState>>,
    pub handler: EguiHandler,
    page: Page,
    remote_id: String,
    id_server: String,
    relay_server: String,
    api_server: String,
    server_key: String,
    settings_error: String,
    pub session: Option<Session<EguiHandler>>,
    io_thread: Option<std::thread::JoinHandle<()>>,
    pub texture: Option<egui::TextureHandle>,
    /// (width, height) of the frame currently shown.
    pub frame_size: (usize, usize),
    /// Where the video is drawn this frame; used to map pointer positions.
    pub video_rect: Option<egui::Rect>,
    pub pressed_mouse_buttons: i32,
    pub dialog: Option<DialogRequest>,
    dialog_input: String,
    dialog_trust: bool,
}

impl EguiApp {
    fn new(state: Arc<Mutex<UiState>>, handler: EguiHandler) -> Self {
        Self {
            state,
            handler,
            page: Page::Home,
            remote_id: String::new(),
            id_server: crate::ui_interface::get_option("custom-rendezvous-server"),
            relay_server: crate::ui_interface::get_option("relay-server"),
            api_server: crate::ui_interface::get_option("api-server"),
            server_key: crate::ui_interface::get_option("key"),
            settings_error: String::new(),
            session: None,
            io_thread: None,
            texture: None,
            frame_size: (0, 0),
            video_rect: None,
            pressed_mouse_buttons: 0,
            dialog: None,
            dialog_input: String::new(),
            dialog_trust: false,
        }
    }

    /// Create a session for `id` and start its IO loop on a new thread, the
    /// same way the Flutter UI does.
    fn begin_connect(
        &mut self,
        id: String,
        conn_type: ConnType,
        password: String,
        extra: Vec<String>,
    ) {
        {
            let mut st = self.state.lock().unwrap();
            st.frames.clear();
            st.displays.clear();
            st.current_display = 0;
            st.display_size = (0, 0);
            st.connected = false;
            st.conn_status = "Connecting…".to_string();
            st.dialogs.clear();
            st.fps = 0;
            st.delay = 0;
            st.bitrate = 0;
            st.peer_username.clear();
            st.peer_hostname.clear();
            st.peer_platform.clear();
            st.peer_version.clear();
        }
        let force_relay = extra.iter().any(|a| a == "--relay");
        let session: Session<EguiHandler> = Session {
            password: password.clone(),
            args: extra,
            server_keyboard_enabled: Arc::new(RwLock::new(true)),
            server_file_transfer_enabled: Arc::new(RwLock::new(true)),
            server_clipboard_enabled: Arc::new(RwLock::new(true)),
            reconnect_count: Arc::new(AtomicUsize::new(0)),
            ui_handler: self.handler.clone(),
            ..Default::default()
        };
        session.lc.write().unwrap().initialize(
            id,
            conn_type,
            None,
            force_relay,
            None,
            None,
            None,
            "",
        );
        let for_thread = session.clone();
        let thread = std::thread::spawn(move || {
            let round = for_thread
                .connection_round_state
                .lock()
                .unwrap()
                .new_round();
            io_loop(for_thread, round);
        });
        self.session = Some(session);
        self.io_thread = Some(thread);
        self.page = Page::Remote;
        self.texture = None;
        self.frame_size = (0, 0);
        self.video_rect = None;
        self.pressed_mouse_buttons = 0;
        self.dialog = None;
        self.dialog_input.clear();
        self.dialog_trust = false;
    }

    fn disconnect(&mut self) {
        if let Some(session) = self.session.as_ref() {
            session.close();
        }
        // The IO loop thread ends; `poll_state` takes us back to the home page.
    }

    /// Move session-side state into UI-thread state: new frames become a
    /// texture, dialogs become the current dialog, and an ended IO loop thread
    /// means the connection is over.
    fn poll_state(&mut self, ctx: &egui::Context) {
        let new_frame = {
            let mut st = self.state.lock().unwrap();
            let want = st.current_display.max(0) as usize;
            let key = if st.frames.contains_key(&want) {
                Some(want)
            } else {
                st.frames.keys().copied().min()
            };
            let taken = key.and_then(|k| {
                let slot = st.frames.get_mut(&k)?;
                if !slot.valid {
                    return None;
                }
                slot.valid = false;
                Some((std::mem::take(&mut slot.pixels), slot.w, slot.h))
            });
            taken
        };
        if let Some((pixels, w, h)) = new_frame {
            let image = egui::ColorImage::new([w, h], pixels);
            match self.texture.take() {
                // Reuse the existing texture: no new allocation, no churn.
                Some(mut handle) => {
                    handle.set(image, egui::TextureOptions::LINEAR);
                    self.texture = Some(handle);
                }
                None => {
                    self.texture = Some(ctx.load_texture(
                        "rustdesk_remote_video",
                        image,
                        egui::TextureOptions::LINEAR,
                    ));
                }
            }
            self.frame_size = (w, h);
            self.video_rect = None;
        }

        if self.dialog.is_none() {
            self.dialog = self.state.lock().unwrap().dialogs.pop_front();
            self.dialog_input.clear();
            self.dialog_trust = false;
        }

        if self.page.is_remote() && self.io_thread.as_ref().map_or(true, |h| h.is_finished()) {
            self.session = None;
            self.io_thread = None;
            self.page = Page::Home;
            self.texture = None;
            self.frame_size = (0, 0);
            self.video_rect = None;
            self.dialog = None;
            let mut st = self.state.lock().unwrap();
            st.connected = false;
            st.conn_status = String::new();
            st.frames.clear();
            st.displays.clear();
            st.dialogs.clear();
            st.fps = 0;
            st.delay = 0;
            st.bitrate = 0;
        }
    }

    fn home_page(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.vertical_centered(|ui| {
            ui.add_space(32.0);
            ui.heading(crate::get_app_name());
            ui.label(format!("Remote desktop · egui preview v{}", crate::VERSION));
            ui.add_space(28.0);
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_min_width(440.0);
                ui.set_max_width(560.0);
                ui.set_min_height(110.0);
                ui.vertical(|ui| {
                    ui.heading("Connect to a device");
                    ui.add_space(8.0);
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut self.remote_id)
                            .hint_text("Enter a RustDesk ID or direct IP address")
                            .desired_width(f32::INFINITY),
                    );
                    let enter =
                        response.has_focus() && ctx.input(|i| i.key_pressed(egui::Key::Enter));
                    ui.add_space(8.0);
                    if ui.button("Connect").clicked() || enter {
                        let id = self.remote_id.trim().to_string();
                        if !id.is_empty() {
                            self.begin_connect(
                                id,
                                ConnType::DEFAULT_CONN,
                                String::new(),
                                Vec::new(),
                            );
                        }
                    }
                });
            });
            ui.add_space(18.0);
            let id = self.state.lock().unwrap().local_id.clone();
            ui.label("This device's ID");
            ui.monospace(if id.is_empty() { "Loading…" } else { &id });
            ui.add_space(22.0);
            ui.horizontal(|ui| {
                if ui.button("Network settings").clicked() {
                    self.page = Page::Settings;
                    self.settings_error.clear();
                }
                ui.label("Video sessions only in this experimental UI");
            });
        });
    }

    fn settings_page(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(24.0);
            ui.heading("Network settings");
            ui.label("Use the server addresses provided by your RustDesk server administrator.");
            ui.add_space(16.0);
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_min_width(460.0);
                ui.set_max_width(600.0);
                ui.label("ID Server");
                ui.add(
                    egui::TextEdit::singleline(&mut self.id_server)
                        .hint_text("id.example.com[:21116]"),
                );
                ui.add_space(8.0);
                ui.label("Relay Server (optional)");
                ui.add(
                    egui::TextEdit::singleline(&mut self.relay_server)
                        .hint_text("relay.example.com[:21117]"),
                );
                ui.add_space(8.0);
                ui.label("API Server (optional)");
                ui.add(
                    egui::TextEdit::singleline(&mut self.api_server)
                        .hint_text("https://api.example.com"),
                );
                ui.add_space(8.0);
                ui.label("Public key (optional)");
                ui.add(
                    egui::TextEdit::singleline(&mut self.server_key).hint_text("Server public key"),
                );
                ui.add_space(12.0);
                if !self.settings_error.is_empty() {
                    ui.colored_label(ui.visuals().error_fg_color, &self.settings_error);
                    ui.add_space(6.0);
                }
                ui.horizontal(|ui| {
                    if ui.button("Back").clicked() {
                        self.page = Page::Home;
                        self.settings_error.clear();
                    }
                    if ui.button("Save server settings").clicked() {
                        let id = self.id_server.trim();
                        let relay = self.relay_server.trim();
                        let api = self.api_server.trim();
                        let key = self.server_key.trim();
                        let id_error = if id.is_empty() {
                            String::new()
                        } else {
                            crate::ui_interface::test_if_valid_server(id.to_string(), true)
                        };
                        let relay_error = if relay.is_empty() {
                            String::new()
                        } else {
                            crate::ui_interface::test_if_valid_server(relay.to_string(), true)
                        };
                        let api_error = if !api.is_empty()
                            && !api.starts_with("http://")
                            && !api.starts_with("https://")
                        {
                            "API Server must start with http:// or https://".to_string()
                        } else {
                            String::new()
                        };
                        self.settings_error = if !id_error.is_empty() {
                            format!("ID Server: {id_error}")
                        } else if !relay_error.is_empty() {
                            format!("Relay Server: {relay_error}")
                        } else {
                            api_error
                        };
                        if self.settings_error.is_empty() {
                            crate::ui_interface::set_option(
                                "custom-rendezvous-server".into(),
                                id.to_string(),
                            );
                            crate::ui_interface::set_option(
                                "relay-server".into(),
                                relay.to_string(),
                            );
                            crate::ui_interface::set_option("api-server".into(), api.to_string());
                            crate::ui_interface::set_option("key".into(), key.to_string());
                            self.page = Page::Home;
                        }
                    }
                });
            });
            ui.add_space(12.0);
            ui.label("Changes are saved to this RustDesk installation's configuration.");
        });
    }

    fn dialog_window(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialog.clone() else {
            return;
        };
        let is_input = view::dialog_needs_keys(&dialog);
        let mut submit = false;
        let mut cancel = false;
        egui::Window::new(dialog.title.clone())
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(360.0);
                ui.label(&dialog.text);
                ui.add_space(8.0);
                if is_input {
                    let hint = if dialog.msgtype.contains("2fa") {
                        "2FA code"
                    } else {
                        "Password"
                    };
                    ui.add(
                        egui::TextEdit::singleline(&mut self.dialog_input)
                            .password(!dialog.msgtype.contains("2fa"))
                            .hint_text(hint),
                    );
                    if dialog.msgtype.contains("2fa") {
                        ui.checkbox(&mut self.dialog_trust, "Trust this device");
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                        if ui.button("OK").clicked()
                            || ctx.input(|i| i.key_pressed(egui::Key::Enter))
                        {
                            submit = true;
                        }
                    });
                } else {
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("OK").clicked() {
                                cancel = true;
                            }
                        });
                    });
                }
            });
        if submit {
            match dialog.msgtype.as_str() {
                "input-password" | "re-input-password" => {
                    if let Some(session) = self.session.as_ref() {
                        session.login(
                            String::new(),
                            String::new(),
                            self.dialog_input.clone(),
                            false,
                        );
                    }
                }
                "input-2fa" => {
                    if let Some(session) = self.session.as_ref() {
                        session.send2fa(self.dialog_input.clone(), self.dialog_trust);
                    }
                }
                _ => {}
            }
            self.dialog_input.clear();
            self.dialog_trust = false;
            self.dialog = None;
        } else if cancel {
            if is_input {
                // Without the credential the connection cannot proceed.
                self.disconnect();
            }
            self.dialog_input.clear();
            self.dialog_trust = false;
            self.dialog = None;
        }
    }
}

impl eframe::App for EguiApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        {
            let mut st = self.state.lock().unwrap();
            if st.ctx.is_none() {
                st.ctx = Some(ctx.clone());
            }
        }
        self.poll_state(&ctx);
        match self.page {
            Page::Home => self.home_page(ui),
            Page::Settings => self.settings_page(ui),
            Page::Remote => view::remote_page(self, ui),
        }
        self.dialog_window(&ctx);
        if self.page.is_remote() {
            // Keep noticing an ended IO loop thread (and any dialog it queued)
            // even while the video is static.
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }
}

impl Drop for EguiApp {
    fn drop(&mut self) {
        // Best effort: tell the peer we are going away before the process ends.
        if let Some(session) = self.session.take() {
            session.close();
        }
    }
}
