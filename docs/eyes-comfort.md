# Eyes Comfort (Screen Dimming, Color Tint & 20-20-20 Breaks)

> Back to [Documentation Index](README.md)

**Eyes Comfort** helps prevent digital eye strain during long coding sessions without touching your display's hardware gamma or fighting desktop Night Light settings. It combines a click-through translucent screen coat (dimming + optional color tints) with a configurable **20-20-20 eye-break reminder**.

---

## 1. Non-Gamma Screen Dimming & Color Tints (`src/eye_comfort/`)

### How the X11 Overlay Works (`src/eye_comfort/overlay.rs`)
- Runs a lightweight, dedicated X11 worker thread (`eye-overlay`) using `x11rb` (`shape` + `xfixes` extensions — zero extra runtime dependencies).
- Creates a single 32-bit TrueColor ARGB `override_redirect` window spanning the entire virtual X11 desktop (`width_in_pixels × height_in_pixels`), covering multi-monitor setups and automatically resyncing when screen geometry changes.
- Sets an **empty `SK::INPUT` shape** via both `XShape` and `XFixes`, making the overlay **100% click-through** — every mouse click, scroll, drag, and keyboard shortcut passes directly to windows underneath.
- Sets EWMH hints (`_NET_WM_WINDOW_TYPE_DOCK`, `_NET_WM_STATE_ABOVE`, `_NET_WM_STATE_STICKY`, `_NET_WM_STATE_SKIP_TASKBAR`, `_NET_WM_STATE_SKIP_PAGER`) so it never steals focus or appears in Alt+Tab or the dock.
- **Covers what opens after it**: a card of the island, a notification or an alert opens above the overlay. The X server says when a window is shown or moved, and the overlay goes back on top at once (at most 30 times a second, so it never races a window that keeps itself on top). GNOME's overview, its own menus and the mouse pointer are drawn above every window, so they stay bright.
- **Automatic cleanup**: Because the window belongs to Sauron's own X11 connection, closing or crashing Sauron immediately destroys the overlay — you can never be stuck with a dimmed screen.
- **No gamma changes**: Never modifies `xrandr` / RandR gamma LUTs.

### Dimming, Tints & Safety Cap (`src/eye_comfort/mod.rs`)
- **Dimming intensity (`0–100%` slider)**: Maps linearly to `0.00–0.75` (`MAX_DIM_ALPHA = 0.75`) black dimming opacity for comfortable late-night sessions.
- **Color tint presets**:
  - **Neutral** (pure black dim, no color shift)
  - **Warm** (`#FFB347`) — gentle yellowish warmth
  - **Candle** (`#FF8C24`) — deeper warm amber-orange
  - **Cool blue** (`#4A90E2`) — subtle cool tint
  - **Soft sage** (`#5CB874`) — calm green tint
  - **Rose** (`#C06C84`) — gentle rose tint
- **Tint warmth / strength (`0–100%` slider)**: Maps to `0.00–0.30` (`MAX_TINT_ALPHA = 0.30`), composited over the black dimming layer using Porter-Duff `source-over` premultiplied ARGB math.
- **Hard readability safety cap**: Total combined overlay opacity is strictly clamped to **`≤ 78%`** (`MAX_COMBINED_ALPHA = 0.78`), guaranteeing text and UI remain readable even if both sliders are at 100%.

### Quick Controls
- **Eyes tab** (`Tab::Eyes`): Full controls for dimming intensity, tint presets, tint strength, 20-20-20 reminder, and the **How it works** info sheet (`Modal::EyeRuleInfo`).
- **Home screen strip** ([`src/app/view/home/mod.rs`](../src/app/view/home/mod.rs)): Live dimming slider and On/Off toggle directly on the Home dashboard, with a click-through link to the full Eyes page.

---

## 2. 20-20-20 Eye-Break Reminder (`src/eye_comfort/mod.rs`, `src/eye_popup.rs`)

Every **20 minutes** (configurable to **20**, **30**, or **40 min**), look away from the screen for **20 seconds** at an object roughly **20 feet (~6+ meters) away** to relax your eye focusing muscles and restore blinking.

- **A note 30 seconds before, in the island** ([`src/app/desktop_clock/tools.rs`](../src/app/desktop_clock/tools.rs)): while the [island](log-time.md#the-island) can be seen, the warning counts down in its pill, with **Start now** and **Snooze 10 min**. Turn this off under **Settings → Island → Also in the island → Eye breaks**. The break itself always keeps its own window, so it still pulls your eyes off the work.
- **Otherwise, a note in its own window** (`sauron --eye-break dark|light warn` in [`src/eye_popup.rs`](../src/eye_popup.rs)), used when the island is off, hidden by a full-screen app, has stopped drawing, or is asking about a Monitor alert (a note already in the island then moves here): a pill at the top of the screen says "Eye break soon" beside a ring that counts the 30 seconds down, with **Snooze** (10 minutes) and **Start**. It is an override-redirect window, drawn over everything without the window manager, so it never takes the keyboard from what you're typing. The countdown waits on it; when the 30 s are up (or on **Start**) the break window opens.
- **Always-on-top break popup** (`sauron --eye-break dark|light` in [`src/eye_popup.rs`](../src/eye_popup.rs)):
  - Runs as a separate lightweight centered window so reminders reach you even when Sauron is minimized or in the background.
  - Displays a live **20-second countdown** over soft colours that melt into the glass: they bloom as the card opens, drift and swell like slow breaths, and sink away at the end, while each new number rises in (all still with GNOME's animations off). It then auto-closes and resets the next cycle. The 20 seconds begin once the card can be seen.
  - Offers **Done**, and **Later**, which asks how much later: **10 min**, **30 min** or **40 min**.
  - Never takes the keyboard, and can be dragged out of the way.
  - Falls back to `notify-send` if spawning the popup fails.
- **Lock-aware auto-pause**: Reuses Sauron's `Log time` screen-lock state (`currently_locked`). Locking your workstation pauses the countdown; staying locked for 20+ seconds automatically resets the timer on unlock.
- **Time away counts only when the screen is locked**: leaving the keyboard and mouse alone doesn't stop the countdown, since reading or watching still strains the eyes. Lock the screen when you walk away.
- **In-app controls**: Live countdown, full-width progress bar, **Take break now**, **Postpone 30m**, **Postpone 40m** (pressed during a break, it's kept when the break window closes), **Reset**, and a **How it works** info sheet explaining the 20-20-20 rule.

---

## 3. Persistence (`settings.ini`)

All Eyes Comfort preferences are saved atomically in `~/.config/sauron/settings.ini`:
- `eye_dim_enabled` (`bool`, default `false`)
- `eye_dim_level` (`0..=100`, default `25`)
- `eye_tint` (`neutral` | `warm_amber` | `candle` | `cool_blue` | `soft_sage` | `muted_rose`, default `warm_amber`)
- `eye_tint_strength` (`0..=100`, default `35`)
- `eye_reminder_enabled` (`bool`, default `false`)
- `eye_interval_mins` (`20` | `30` | `40`, default `20`)

---

## Code Map

| File | Responsibility |
| --- | --- |
| [`src/eye_comfort/mod.rs`](../src/eye_comfort/mod.rs) | `EyeTint`, `EyeComfortConfig`, premultiplied ARGB safety clamping (`MAX_DIM_ALPHA`, `MAX_COMBINED_ALPHA`), `BreakTimer` state machine, unit tests |
| [`src/eye_comfort/overlay.rs`](../src/eye_comfort/overlay.rs) | Dedicated X11 click-through 32-bit ARGB overlay thread (`OverlayHandle`) |
| [`src/eye_popup.rs`](../src/eye_popup.rs) | Standalone `--eye-break` always-on-top 20-second break countdown window, and the `warn` note 30 seconds before |
| [`src/app/update/eyes.rs`](../src/app/update/eyes.rs) | `EyesState`, dimming/tint/timer message handlers, and break popup lifecycle |
| [`src/app/desktop_clock/tools.rs`](../src/app/desktop_clock/tools.rs) | The 30-second warning in the island, when the island can be seen |
| [`src/app/view/eyes.rs`](../src/app/view/eyes.rs) | `Eyes` tab UI, progress bar, tint swatches, and `Modal::EyeRuleInfo` ("How it works" sheet) |
| [`src/app/view/home/mod.rs`](../src/app/view/home/mod.rs) | Home dashboard quick Eyes Comfort strip with live dimming slider and toggle |
| [`src/config/parse.rs`](../src/config/parse.rs), [`src/config/serialize.rs`](../src/config/serialize.rs) | INI parsing, clamping, and serialization for `eye_*` settings |
