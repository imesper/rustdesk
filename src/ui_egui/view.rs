//! The remote session page: shows the peer's video and forwards local input.
//!
//! Input is read from egui's raw event list each frame and translated onto the
//! RustDesk mouse/keyboard protocol via the [`crate::ui_session_interface::Session`]
//! API, the same calls the Flutter and Sciter UIs make.

use egui::load::SizedTexture;
use egui::{Event, Key, MouseWheelUnit, PointerButton, Pos2, Vec2};

use crate::{
    client::Interface,
    common::input::{
        MOUSE_BUTTON_BACK, MOUSE_BUTTON_FORWARD, MOUSE_BUTTON_LEFT, MOUSE_BUTTON_RIGHT,
        MOUSE_BUTTON_WHEEL, MOUSE_TYPE_DOWN, MOUSE_TYPE_MOVE, MOUSE_TYPE_UP, MOUSE_TYPE_WHEEL,
    },
    ui_session_interface::Session,
};

use super::{handler::DialogRequest, EguiApp};

/// Dialog types where the user has to type something: while one is open the
/// key events must stay with egui (for its text widget) instead of being
/// forwarded to the peer.
pub fn dialog_needs_keys(dialog: &DialogRequest) -> bool {
    dialog.msgtype.contains("password") || dialog.msgtype.contains("2fa")
}

/// Map an egui key onto the key name [`Session::input_key`] expects: a single
/// character for printable keys, or a `KEY_MAP` name for the special keys.
fn key_to_name(key: Key) -> Option<String> {
    let chr = match key {
        Key::A => 'a',
        Key::B => 'b',
        Key::C => 'c',
        Key::D => 'd',
        Key::E => 'e',
        Key::F => 'f',
        Key::G => 'g',
        Key::H => 'h',
        Key::I => 'i',
        Key::J => 'j',
        Key::K => 'k',
        Key::L => 'l',
        Key::M => 'm',
        Key::N => 'n',
        Key::O => 'o',
        Key::P => 'p',
        Key::Q => 'q',
        Key::R => 'r',
        Key::S => 's',
        Key::T => 't',
        Key::U => 'u',
        Key::V => 'v',
        Key::W => 'w',
        Key::X => 'x',
        Key::Y => 'y',
        Key::Z => 'z',
        Key::Num0 => '0',
        Key::Num1 => '1',
        Key::Num2 => '2',
        Key::Num3 => '3',
        Key::Num4 => '4',
        Key::Num5 => '5',
        Key::Num6 => '6',
        Key::Num7 => '7',
        Key::Num8 => '8',
        Key::Num9 => '9',
        Key::Space => ' ',
        Key::Comma => ',',
        Key::Period => '.',
        Key::Slash => '/',
        Key::Semicolon => ';',
        Key::Quote => '\'',
        Key::OpenBracket => '[',
        Key::CloseBracket => ']',
        Key::Backslash => '\\',
        Key::Backtick => '`',
        Key::Minus => '-',
        Key::Equals => '=',
        Key::Plus => '+',
        Key::Colon => ':',
        Key::Questionmark => '?',
        Key::Exclamationmark => '!',
        Key::Pipe => '|',
        Key::OpenCurlyBracket => '{',
        Key::CloseCurlyBracket => '}',
        _ => {
            let name = match key {
                Key::Enter => "VK_ENTER",
                Key::Backspace => "VK_BACK",
                Key::Tab => "VK_TAB",
                Key::Escape => "VK_ESCAPE",
                Key::Delete => "VK_DELETE",
                Key::Insert => "VK_INSERT",
                Key::Home => "VK_HOME",
                Key::End => "VK_END",
                Key::PageUp => "VK_PRIOR",
                Key::PageDown => "VK_NEXT",
                Key::ArrowUp => "VK_UP",
                Key::ArrowDown => "VK_DOWN",
                Key::ArrowLeft => "VK_LEFT",
                Key::ArrowRight => "VK_RIGHT",
                Key::F1 => "VK_F1",
                Key::F2 => "VK_F2",
                Key::F3 => "VK_F3",
                Key::F4 => "VK_F4",
                Key::F5 => "VK_F5",
                Key::F6 => "VK_F6",
                Key::F7 => "VK_F7",
                Key::F8 => "VK_F8",
                Key::F9 => "VK_F9",
                Key::F10 => "VK_F10",
                Key::F11 => "VK_F11",
                Key::F12 => "VK_F12",
                Key::ShiftLeft | Key::ShiftRight => "VK_SHIFT",
                Key::ControlLeft | Key::ControlRight => "VK_CONTROL",
                Key::AltLeft | Key::AltRight => "VK_MENU",
                // The Super/Command key; the peer decides what it means.
                Key::SuperLeft | Key::SuperRight => "Meta",
                Key::CapsLock => "VK_CAPITAL",
                Key::PrintScreen => "VK_PRINT",
                Key::Pause => "VK_PAUSE",
                Key::Menu => "Apps",
                Key::Clear => "VK_CLEAR",
                Key::Help => "VK_HELP",
                Key::Sleep => "VK_SLEEP",
                // Layout-dependent or unused keys are not forwarded.
                _ => return None,
            };
            return Some(name.to_string());
        }
    };
    Some(chr.to_string())
}

fn button_to_mask(button: PointerButton) -> i32 {
    match button {
        PointerButton::Primary => MOUSE_BUTTON_LEFT,
        PointerButton::Secondary => MOUSE_BUTTON_RIGHT,
        PointerButton::Middle => MOUSE_BUTTON_WHEEL,
        PointerButton::Extra1 => MOUSE_BUTTON_BACK,
        PointerButton::Extra2 => MOUSE_BUTTON_FORWARD,
    }
}

/// Translate a pointer position in the video rect onto peer pixel coordinates.
/// `clamp` keeps drags at the video edge when the pointer leaves the video area.
fn map_to_remote(app: &EguiApp, pos: Pos2, clamp: bool) -> Option<(i32, i32)> {
    let rect = app.video_rect?;
    let (fw, fh) = app.frame_size;
    if fw == 0 || fh == 0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return None;
    }
    if !clamp && !rect.contains(pos) {
        return None;
    }
    let x = ((pos.x - rect.min.x) * fw as f32 / rect.width()).clamp(0.0, fw as f32 - 1.0) as i32;
    let y = ((pos.y - rect.min.y) * fh as f32 / rect.height()).clamp(0.0, fh as f32 - 1.0) as i32;
    Some((x, y))
}

/// Forward this frame's input to the session. Key events are removed from
/// egui's event list while the remote page owns the keyboard, so egui widgets
/// do not also react to them.
fn forward_input(app: &mut EguiApp, ctx: &egui::Context) {
    let Some(session) = app.session.as_ref() else {
        return;
    };
    let mods = ctx.input(|i| i.modifiers);

    // Keys: take them out of egui's list unless an input dialog needs them.
    let mut keys: Vec<(Key, bool, egui::Modifiers)> = Vec::new();
    let mut text = Vec::new();
    let filter_keys = app.dialog.as_ref().map_or(true, |d| !dialog_needs_keys(d));
    if filter_keys {
        ctx.input_mut(|i| {
            i.events.retain(|e| match e {
                Event::Key {
                    key,
                    pressed,
                    modifiers,
                    ..
                } => {
                    keys.push((*key, *pressed, *modifiers));
                    false
                }
                Event::Text(value) => {
                    text.push(value.clone());
                    false
                }
                _ => true,
            });
        });
    }
    let has_text = !text.is_empty();
    for (key, pressed, key_mods) in keys {
        if let Some(name) = key_to_name(key) {
            // Printable input is sent as text below so keyboard layouts and
            // composed characters are preserved; keep physical key events for shortcuts.
            if name.chars().count() == 1
                && (has_text || (!key_mods.ctrl && !key_mods.alt && !key_mods.command))
            {
                continue;
            }
            session.input_key(
                &name,
                pressed,
                false,
                key_mods.alt,
                key_mods.ctrl,
                key_mods.shift,
                key_mods.command,
            );
        }
    }
    for value in text {
        session.input_string(&value);
    }

    // Mouse buttons, motion and wheel: read from the events egui keeps.
    let mut buttons: Vec<(PointerButton, bool, Pos2)> = Vec::new();
    let mut moves: Vec<Pos2> = Vec::new();
    let mut wheels: Vec<(Vec2, MouseWheelUnit)> = Vec::new();
    ctx.input(|i| {
        for e in &i.events {
            match e {
                Event::PointerButton {
                    button,
                    pressed,
                    pos,
                    ..
                } => buttons.push((*button, *pressed, *pos)),
                Event::PointerMoved(pos) => moves.push(*pos),
                Event::MouseWheel { delta, unit, .. } => wheels.push((*delta, *unit)),
                _ => {}
            }
        }
    });

    for (button, pressed, pos) in buttons {
        let button_mask = button_to_mask(button);
        let bit = button_mask << 3;
        if pressed {
            if let Some((x, y)) = map_to_remote(app, pos, false) {
                app.pressed_mouse_buttons |= bit;
                session.send_mouse(
                    MOUSE_TYPE_DOWN | bit,
                    x,
                    y,
                    mods.alt,
                    mods.ctrl,
                    mods.shift,
                    mods.command,
                );
            }
        } else if app.pressed_mouse_buttons & bit != 0 {
            if let Some((x, y)) = map_to_remote(app, pos, true) {
                session.send_mouse(
                    MOUSE_TYPE_UP | bit,
                    x,
                    y,
                    mods.alt,
                    mods.ctrl,
                    mods.shift,
                    mods.command,
                );
            }
            app.pressed_mouse_buttons &= !bit;
        }
    }
    for pos in moves {
        if let Some((x, y)) = map_to_remote(app, pos, app.pressed_mouse_buttons != 0) {
            session.send_mouse(
                MOUSE_TYPE_MOVE,
                x,
                y,
                mods.alt,
                mods.ctrl,
                mods.shift,
                mods.command,
            );
        }
    }
    for (delta, _unit) in wheels {
        // Same convention as the Flutter client: keep the dominant axis,
        // invert its sign, one unit per gesture.
        let mut dx = delta.x;
        let mut dy = delta.y;
        if dx.abs() > dy.abs() {
            dy = 0.0;
        } else {
            dx = 0.0;
        }
        let dx = if dx > 0.0 {
            -1
        } else if dx < 0.0 {
            1
        } else {
            0
        };
        let dy = if dy > 0.0 {
            -1
        } else if dy < 0.0 {
            1
        } else {
            0
        };
        session.send_mouse(
            MOUSE_TYPE_WHEEL,
            dx,
            dy,
            mods.alt,
            mods.ctrl,
            mods.shift,
            mods.command,
        );
    }
}

/// Render the toolbar row and the video, and forward input. `app.video_rect`
/// is refreshed every frame and used to map pointer positions next frame.
pub fn remote_page(app: &mut EguiApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    forward_input(app, &ctx);

    egui::Panel::top("rustdesk_egui_toolbar").show(ui, |ui| {
        ui.horizontal(|ui| {
            let peer = app.session.as_ref().map(|s| s.get_id()).unwrap_or_default();
            let hostname = app.state.lock().unwrap().peer_hostname.clone();
            let mut label = peer;
            if !hostname.is_empty() {
                label.push(' ');
                label.push_str(&format!("@{hostname}"));
            }
            ui.monospace(label);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Disconnect").clicked() {
                    app.disconnect();
                }
                let st = app.state.lock().unwrap();
                if st.fps > 0 || st.delay > 0 {
                    ui.label(format!("{} fps, {} ms", st.fps, st.delay));
                }
            });
        });
    });

    egui::CentralPanel::default().show(ui, |ui| {
        ui.with_layout(
            egui::Layout::top_down(egui::Align::Center),
            |ui| match app.texture.as_ref() {
                Some(handle) => {
                    let (fw, fh) = app.frame_size;
                    let avail = ui.available_size();
                    if fw > 0 && fh > 0 && avail.x > 0.0 && avail.y > 0.0 {
                        let scale = (avail.x / fw as f32).min(avail.y / fh as f32);
                        let size = Vec2::new(fw as f32 * scale, fh as f32 * scale);
                        let slack = (avail.y - size.y).max(0.0);
                        ui.add_space(slack / 2.0);
                        let resp = ui.add(
                            egui::Image::from_texture(SizedTexture::from_handle(handle))
                                .fit_to_exact_size(size),
                        );
                        app.video_rect = Some(resp.rect);
                        ui.add_space(slack / 2.0);
                    }
                }
                None => {
                    ui.spinner();
                    ui.label(app.state.lock().unwrap().conn_status.clone());
                }
            },
        );
    });
}
