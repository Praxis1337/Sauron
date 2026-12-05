# Linux Top-Bar Extension (GNOME Shell 42+)

> Back to [Documentation Index](README.md)

Sauron includes an optional, editable **GNOME Shell top-bar extension** (`sauron-bar@praxis13.github.io`, targeting GNOME Shell 42–44 on Ubuntu 22.04 LTS) that surfaces live **Log time** and **Focus timer** controls directly in your desktop top bar, with a reserved slot ready for future **Prayer Times**.

---

## 1. Architecture & IPC

Sauron stays the single source of truth; the extension is a lightweight, reactive GJS client:

- **State push (`$XDG_RUNTIME_DIR/sauron/panel.json`, mode `0600`)**:
  - Written atomically (temp file + rename) by [`src/panel_ext/mod.rs`](../src/panel_ext/mod.rs) and [`src/app/update/panel.rs`](../src/app/update/panel.rs).
  - Watched by the extension via `Gio.FileMonitor` (near-0% idle CPU), with a 15 s heartbeat while idle and instant updates while the Focus timer runs.
  - Removed cleanly when Sauron quits so the top bar falls back to a minimal offline `"Sauron"` indicator with **Open Sauron**.
- **Interactive commands (`$XDG_RUNTIME_DIR/sauron/instance.sock`, mode `0600`)**:
  - Reuses Sauron's existing single-instance Unix socket ([`src/instance.rs`](../src/instance.rs)):
    - `timer\ttoggle` — Start/Pause Focus timer (also bound to **middle-click** on the top-bar indicator)
    - `timer\treset` — Reset Focus timer
    - `timer\tmode\t<flow|sprint|pomodoro>` — Switch timer mode
    - `panel\t<key>\t<value>` — Edit top-bar preferences live from the dropdown's **Customize bar** submenu
    - `tab\t<logtime|focus|settings>` — Bring Sauron forward on that tab
    - `show` — Bring Sauron window forward

---

## 2. Editable Widgets & Per-Widget Detail Modes

Configured in **Settings → Top bar** (or from the top-bar dropdown's **Customize bar** submenu) and persisted in `settings.ini`:

- **Log time** (`panel_show_logtime`, `panel_logtime_mode`):
  - **Minimal**: Today's logged time (`1h 09m`)
  - **Daily**: Today + remaining daily goal (`1h 09m · 5h 51m left`)
  - **Full**: Today + daily remaining + weekly total (`1h 09m · 5h 51m left · 25h 13m/wk`)
- **Focus timer** (`panel_show_timer`, `panel_timer_mode`):
  - **Clock**: Play/pause glyph + live clock (`▶ 24:45`)
  - **With task**: Clock + attached task title (`▶ 24:45 · Fix parser…`)
- **Prayer times** *(reserved slot)*:
  - `panel.json` already includes `"prayer": null` and `panel_show_prayer` / `panel_prayer_mode` (`countdown` | `full`) so Prayer Times plugs in without any IPC or extension rewrite.
- **Layout & goals**:
  - Top-bar position (`left` / `center` / `right`), widget order (`↑` / `↓`), and configurable **Daily hours goal** (default `7h`) & **Weekly hours goal** (default `35h`).

---

## 3. Installation & First-Time GNOME Reload

1. Open **Sauron → Settings → Top bar** and click **Install**.
2. Sauron copies the embedded bundle (`metadata.json`, `extension.js`, `stylesheet.css`) into `~/.local/share/gnome-shell/extensions/sauron-bar@praxis13.github.io/`.
3. **First install only on GNOME 42 (X11)**: reload GNOME Shell once (`Alt+F2` → type `r` → Enter, or re-login) so GNOME discovers the new folder, then click **Enable**. All later setting edits apply immediately with zero restarts.

---

## Code Map

| File | Responsibility |
| --- | --- |
| [`src/panel_ext/mod.rs`](../src/panel_ext/mod.rs) | `PanelPrefs`, per-widget detail modes, JSON state serializer, atomic `panel.json` writer, and GNOME extension installer/status probe |
| [`src/instance.rs`](../src/instance.rs) | Extended Unix socket `Request` parser (`tab`, `timer`, `panel`, `show`, `browser`) |
| [`src/app/update/panel.rs`](../src/app/update/panel.rs) | Live `panel.json` sync, extension install/toggle handlers, and incoming socket command dispatch |
| [`src/app/view/settings.rs`](../src/app/view/settings.rs) | **Settings → Top bar** UI (install/enable, position, per-widget toggles & detail modes, ordering, daily/weekly goals) |
| [`assets/gnome-extension/metadata.json`](../assets/gnome-extension/metadata.json) | GNOME Shell 42–44 extension metadata |
| [`assets/gnome-extension/extension.js`](../assets/gnome-extension/extension.js) | GJS top-bar indicator, live dropdown menu, middle-click timer toggle, and Customize submenu |
| [`assets/gnome-extension/stylesheet.css`](../assets/gnome-extension/stylesheet.css) | Top-bar pill and dropdown styling |
