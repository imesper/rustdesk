//! Shared UI state and the [`InvokeUiSession`] implementation for the egui UI.
//!
//! The session's IO loop runs on its own thread and talks to the UI thread only
//! through [`UiState`]; every callback that carries something the user can see
//! stores it here and asks egui for a repaint.

use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
};

use base::message_proto::*;
use hbb_common::{log, rendezvous_proto::ConnType};

use crate::{client::QualityStatus, ui_session_interface::InvokeUiSession};

/// A decoded video frame waiting to be shown, per display.
#[derive(Default)]
pub struct FrameSlot {
    pub pixels: Vec<egui::Color32>,
    pub w: usize,
    pub h: usize,
    /// Set when a new frame arrived that the UI has not consumed yet.
    pub valid: bool,
}

/// A message the session wants to show as a dialog.
#[derive(Clone)]
pub struct DialogRequest {
    pub msgtype: String,
    pub title: String,
    pub text: String,
    pub link: String,
}

/// Everything the IO loop tells the UI thread. Guarded by one mutex; the UI
/// thread takes what it needs each frame, the IO thread only ever pushes.
#[derive(Default)]
pub struct UiState {
    /// Set once so session callbacks can request repaints from their thread.
    pub ctx: Option<egui::Context>,
    pub stop_poll: Arc<AtomicBool>,
    pub frames: HashMap<usize, FrameSlot>,
    pub displays: Vec<DisplayInfo>,
    pub current_display: i32,
    pub display_size: (i32, i32),
    pub peer_username: String,
    pub peer_hostname: String,
    pub peer_platform: String,
    pub peer_version: String,
    pub connected: bool,
    pub conn_status: String,
    pub fps: i32,
    pub delay: i32,
    pub bitrate: i32,
    pub local_id: String,
    pub dialogs: VecDeque<DialogRequest>,
}

/// Msgbox types that are transient connection chatter: they go to the status
/// line instead of popping a modal dialog.
fn is_status_msgtype(msgtype: &str) -> bool {
    matches!(
        msgtype,
        "connecting" | "success" | "wait-remote-accept-nook" | "restarting"
    )
}

const MAX_QUEUED_DIALOGS: usize = 32;

#[derive(Clone, Default)]
pub struct EguiHandler {
    pub state: Arc<Mutex<UiState>>,
}

impl EguiHandler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ask the UI thread for a repaint, if it has registered its context yet.
    pub fn repaint(&self) {
        if let Some(ctx) = self.state.lock().unwrap().ctx.as_ref() {
            ctx.request_repaint();
        }
    }

    fn lock(&self) -> MutexGuard<'_, UiState> {
        self.state.lock().unwrap()
    }
}

impl InvokeUiSession for EguiHandler {
    // The remote cursor is not drawn by this UI yet; the local cursor stays
    // visible over the video instead.
    fn set_cursor_data(&self, _cd: CursorData) {}
    fn set_cursor_id(&self, _id: String) {}
    fn set_cursor_position(&self, _cp: CursorPosition) {}

    fn set_display(&self, _x: i32, _y: i32, w: i32, h: i32, _cursor_embedded: bool, _scale: f64) {
        self.lock().display_size = (w, h);
    }

    fn switch_display(&self, display: &SwitchDisplay) {
        self.lock().current_display = display.display;
    }

    fn set_peer_info(&self, pi: &PeerInfo) {
        let mut st = self.lock();
        st.peer_username = pi.username.clone();
        st.peer_hostname = pi.hostname.clone();
        st.peer_platform = pi.platform.clone();
        st.peer_version = pi.version.clone();
        st.displays = pi.displays.clone();
        st.current_display = pi.current_display;
    }

    fn set_displays(&self, displays: &Vec<DisplayInfo>) {
        self.lock().displays = displays.clone();
    }

    fn set_platform_additions(&self, _data: &str) {}

    fn on_connected(&self, _conn_type: ConnType) {
        {
            let mut st = self.lock();
            st.connected = true;
            st.conn_status = "Connected".to_string();
        }
        self.repaint();
    }

    fn update_privacy_mode(&self) {}

    fn set_permission(&self, _name: &str, _value: bool) {}

    fn close_success(&self) {}

    fn update_quality_status(&self, qs: QualityStatus) {
        {
            let mut st = self.lock();
            st.fps = qs.fps.values().copied().sum();
            st.delay = qs.delay.unwrap_or(0);
            st.bitrate = qs.target_bitrate.unwrap_or(0);
        }
        self.repaint();
    }

    fn set_connection_type(&self, is_secured: bool, direct: bool, stream_type: &str) {
        {
            let mut st = self.lock();
            let mut status = Vec::new();
            status.push(if is_secured { "secured" } else { "not secured" });
            status.push(if direct { "direct" } else { "relay" });
            status.push(stream_type);
            st.conn_status = status
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(", ");
        }
        self.repaint();
    }

    fn set_fingerprint(&self, _fingerprint: String) {}

    // File transfer / terminal / voice call / printer job plumbing is not part
    // of this UI yet; log enough to diagnose a session that needs it.
    fn job_error(&self, id: i32, err: String, _file_num: i32) {
        log::warn!("job {id} error: {err}");
    }
    fn job_done(&self, _id: i32, _file_num: i32) {}
    fn clear_all_jobs(&self) {}
    fn new_message(&self, msg: String) {
        log::debug!("chat message: {msg}");
    }
    fn update_transfer_list(&self) {}
    fn load_last_job(&self, _cnt: i32, _job_json: &str, _auto_start: bool) {}
    fn update_folder_files(
        &self,
        _id: i32,
        _entries: &Vec<FileEntry>,
        _path: String,
        _is_local: bool,
        _only_count: bool,
    ) {
    }
    fn confirm_delete_files(&self, _id: i32, _i: i32, _name: String) {}
    fn override_file_confirm(
        &self,
        _id: i32,
        _file_num: i32,
        _to: String,
        _is_upload: bool,
        _is_identical: bool,
    ) {
    }
    fn update_block_input_state(&self, _on: bool) {}
    fn job_progress(&self, _id: i32, _file_num: i32, _speed: f64, _finished_size: f64) {}
    fn adapt_size(&self) {}

    fn on_rgba(&self, display: usize, rgba: &mut scrap::ImageRgb) {
        let w = rgba.w;
        let h = rgba.h;
        if w == 0 || h == 0 {
            return;
        }
        // The decoder fills `rgba.raw` according to `rgba.fmt`; in this build
        // (no `flutter` feature) that is ARGB, i.e. 0xAARRGGBB pixels.
        let bytes_per_pixel = match rgba.fmt {
            scrap::ImageFormat::Raw => 3,
            scrap::ImageFormat::ARGB | scrap::ImageFormat::ABGR => 4,
        };
        let align = rgba.align;
        let stride = if align > 1 {
            (w * bytes_per_pixel + align - 1) & !(align - 1)
        } else {
            w * bytes_per_pixel
        };
        let mut pixels = Vec::with_capacity(w * h);
        for row in 0..h {
            let row_start = row * stride;
            for col in 0..w {
                let o = row_start + col * bytes_per_pixel;
                let (r, g, b) = match rgba.fmt {
                    scrap::ImageFormat::Raw => (rgba.raw[o], rgba.raw[o + 1], rgba.raw[o + 2]),
                    scrap::ImageFormat::ARGB => (rgba.raw[o + 2], rgba.raw[o + 1], rgba.raw[o]),
                    scrap::ImageFormat::ABGR => (rgba.raw[o], rgba.raw[o + 1], rgba.raw[o + 2]),
                };
                pixels.push(egui::Color32::from_rgb(r, g, b));
            }
        }
        {
            let mut st = self.lock();
            let slot = st.frames.entry(display).or_default();
            slot.pixels = pixels;
            slot.w = w;
            slot.h = h;
            slot.valid = true;
        }
        self.repaint();
    }

    fn msgbox(&self, msgtype: &str, title: &str, text: &str, link: &str, _retry: bool) {
        {
            let mut st = self.lock();
            if is_status_msgtype(msgtype) {
                st.conn_status = text.to_string();
            } else {
                // The IO loop can report the same error repeatedly while a
                // connection is retried; keep one copy of each in a row.
                let last_same = st.dialogs.back().is_some_and(|last| {
                    last.msgtype == msgtype && last.title == title && last.text == text
                });
                if !last_same && st.dialogs.len() < MAX_QUEUED_DIALOGS {
                    st.dialogs.push_back(DialogRequest {
                        msgtype: msgtype.to_string(),
                        title: title.to_string(),
                        text: text.to_string(),
                        link: link.to_string(),
                    });
                }
            }
        }
        self.repaint();
    }

    fn cancel_msgbox(&self, _tag: &str) {}
    fn switch_back(&self, _id: &str) {}
    fn portable_service_running(&self, _running: bool) {}
    fn on_voice_call_started(&self) {}
    fn on_voice_call_closed(&self, _reason: &str) {}
    fn on_voice_call_waiting(&self) {}
    fn on_voice_call_incoming(&self) {}

    // Only the Flutter UI pulls frames this way; the egui UI reads
    // `UiState::frames` directly.
    fn get_rgba(&self, _display: usize) -> *const u8 {
        std::ptr::null()
    }
    fn next_rgba(&self, _display: usize) {}

    fn set_multiple_windows_session(&self, _sessions: Vec<WindowsSession>) {}
    fn set_current_display(&self, disp_idx: i32) {
        self.lock().current_display = disp_idx;
    }
    fn update_record_status(&self, _start: bool) {}
    fn printer_request(&self, _id: i32, _path: String) {}
    fn handle_screenshot_resp(&self, _sid: String, _msg: String) {}
    fn handle_terminal_response(&self, _response: TerminalResponse) {}
}
