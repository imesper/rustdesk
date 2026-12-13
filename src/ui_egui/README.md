# egui UI (`src/ui_egui/`) — status vs. the Flutter UI

An alternative desktop UI built on [egui](https://docs.rs/egui) with no Sciter or
Flutter in the dependency graph. Build and run it with:

```sh
VCPKG_ROOT=~/vcpkg cargo build --no-default-features --features egui-ui,use_dasp
```

It reuses all of RustDesk's session logic (`Session<T: InvokeUiSession>`,
rendezvous, codec, input injection) — only the presentation layer is new.

## What works today

| Area | Status |
| --- | --- |
| Home page: your ID, connect to a remote ID | ✅ |
| Connect by ID (`--connect`, `--play`, `--view-camera`, `--file-transfer`, `--port-forward`, `--rdp`, `--terminal` CLI args parsed) | ✅ |
| Password / 2FA / error dialogs | ✅ |
| Remote video display (ARGB frames → egui texture) | ✅ |
| Mouse + keyboard input forwarding to the remote | ✅ |
| Server settings page (ID / relay / API server, key) | ✅ partial |

## Missing compared to the Flutter UI

### Home / address book
- Peer list, address book, grouping, tags, search
- Recent sessions and one-click reconnect
- Wake on LAN, password sync, permanent/2FA credential management
- Direct-IP / scan-to-connect entry points (mobile QR scan has no desktop analogue)

### Settings (Flutter has ~15 option pages; egui has one server-address form)
- Network, security (key/encryption, persistent password, allow-whitelist),
  display, options (block mode, format, clipboard, audio, recording), account,
  sharing via server, terminal, file transfer, plugin, theme, language,
  keyboard-shortcut configuration, privacy-mode indicator

### Remote session toolbar
- Display selection / switch display, multi-monitor layout
- Mouse mode toggle (click / block / undo-redirect), keyboard mode (map / translate / insert)
- Clipboard sync toggle, audio toggle, remote cursor options
- Video quality / adaptive resolution / codec selection, image quality slider
- Scale / original-size / fit-window modes, fullscreen
- Record session, screenshot, command palette, chat, block-input state
- Connection info: latency, connection type, direct/relay, fingerprint display

### Session management
- Multiple session tabs / multiple windows (egui UI is single-window, single-session)
- Session list / reconnect after close, "switch back" handling

### Feature pages (Flutter desktop tabs)
- File manager (transfer jobs, progress, drag & drop) — job callbacks are received but not shown
- Port-forward manager
- Terminal page (response callbacks exist, no UI)
- Camera view page
- Chat page, voice-call UI (incoming/waiting/started callbacks are no-ops)

### Platform integration
- Tray icon and menu bar (tao/tray-icon are in the dependency graph but unwired)
- Auto-update check / install UI
- Service install / elevation (UAC, prompt for admin) flows
- Wayland / Linux desktop specifics (portal, clipboard provider)
- Localization (`src/lang/*` is not loaded by this UI) and theming
- Mobile support entirely (this UI is desktop-only by design)

## Known implementation notes

- Video: `on_rgba` converts `scrap::ImageRgb` (0xAARRGGBB in non-flutter builds)
  to egui `Color32`; a single `TextureHandle` is reused per frame (no per-frame
  texture allocation).
- Mouse wheel: sign convention copied from the Flutter client is **not yet
  verified empirically** against egui/winit deltas.
- `get_id()` is a blocking IPC call; it is polled from a background thread,
  never on the UI thread.
- Most `InvokeUiSession` methods are deliberate no-ops (see `handler.rs`);
  filling them in is how the missing features above would be added.
