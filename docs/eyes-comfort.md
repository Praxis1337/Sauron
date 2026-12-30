# Eyes Comfort (Screen Dimming, Color Tint & 20-20-20 Breaks)

> Back to [Documentation Index](README.md)

**Eyes Comfort** helps prevent digital eye strain during long coding sessions without fighting desktop Night Light settings. It combines a translucent screen coat (dimming + optional color tints) with a configurable **20-20-20 eye-break reminder**.

---

## 1. Screen Dimming & Color Tints (`src/eye_comfort/`)

### Through the screen's colour tables (`src/eye_comfort/gamma.rs`)
Sauron dims the screen through its colour tables (RandR gamma), from one thread of its own (`eye-overlay`, in `src/eye_comfort/overlay.rs`).
- **Everything is dimmed**: windows, the island and notifications, and also what GNOME draws above every window: its overview and app list, its menus, Alt+Tab and the lock screen, and on most graphics cards the mouse pointer. Nothing flashes as they open or close.
- **The colours stay right**: the tables are worked out so that every colour comes out as it would under a see-through coat of the chosen level and tint. Screenshots keep their normal brightness.
- **Night Light is kept**: its colours are dimmed, and put back exactly. The tables are looked at twice a second. When something else changes them, the window below dims the screen instead until they've stayed unchanged for two and a half minutes, so that each step of Night Light at dusk and dawn doesn't show bright for a moment. A program that sets its colours over and over (Redshift) is left alone for longer each time, up to an hour. Going from one to the other can show for a frame.
- **Never stuck dimmed**: the X server keeps these tables when a program ends. So what to put back is first written down on the X server (a property of the root window), and a helper (`sauron --eye-guard`, running while the screen is dimmed) puts it back if Sauron crashes or is killed. If the helper is killed too, Sauron does it as it next starts. A table something else changed since is never overwritten. Some games keep the tables as they start and put them back as they end: a dimmed one that comes back exactly as it was is recognised, so the screen isn't dimmed twice. **Not recognised**: a table another program worked out from a dimmed one. Redshift and `xcalib -alter` do that if they start while the screen is dimmed, and it then stays too dark until they end; start them with dimming off.

### The window, where the tables can't be used (`src/eye_comfort/overlay.rs`)
In a Wayland session, without the helper, on a screen without colour tables, and while Night Light is changing, a window dims the screen:
- A single 32-bit TrueColor ARGB `override_redirect` window spanning the entire virtual X11 desktop (`width_in_pixels × height_in_pixels`), covering multi-monitor setups and automatically resyncing when screen geometry changes.
- An **empty `SK::INPUT` shape** via both `XShape` and `XFixes` makes it **100% click-through** — every mouse click, scroll, drag, and keyboard shortcut passes directly to windows underneath.
- EWMH hints (`_NET_WM_WINDOW_TYPE_DOCK`, `_NET_WM_STATE_ABOVE`, `_NET_WM_STATE_STICKY`, `_NET_WM_STATE_SKIP_TASKBAR`, `_NET_WM_STATE_SKIP_PAGER`) keep it from stealing focus or appearing in Alt+Tab or the dock.
- **Covers what opens after it**: a card of the island, a notification or an alert opens above the window. The X server says when a window is shown or moved, and it goes back on top at once (at most 30 times a second, so it never races a window that keeps itself on top). GNOME's own menus and the mouse pointer are drawn above every window, so they stay bright.
- **In GNOME's overview and app list**, which hide every window, the colour tables dim the screen where they can. GNOME Shell says when its overview opens and closes, however that's done ([`src/overview.rs`](../src/overview.rs) listens to `OverviewActive` on the session bus).
- **Automatic cleanup**: the window belongs to Sauron's own X11 connection, so closing or crashing Sauron destroys it at once.

### Dimming, Tints & Safety Cap (`src/eye_comfort/mod.rs`)
- **Dimming intensity (`0–100%` slider)**: Maps linearly to `0.00–0.45` (`MAX_DIM_ALPHA = 0.45`) black dimming opacity.
- **Color tint presets**:
  - **Neutral** (pure black dim, no color shift)
  - **Warm** (`#FFB347`) — gentle yellowish warmth
  - **Candle** (`#FF8C24`) — deeper warm amber-orange
  - **Cool blue** (`#4A90E2`) — subtle cool tint
  - **Soft sage** (`#5CB874`) — calm green tint
  - **Rose** (`#C06C84`) — gentle rose tint
- **Tint strength (`eye_tint_strength`, `0–100%`)**: kept as saved, 35% at first; it has no slider, so a colour is one choice. Picking a colour with a strength saved at 0 brings back 35%. Maps to `0.00–0.30` (`MAX_TINT_ALPHA = 0.30`), composited over the black dimming layer using Porter-Duff `source-over` premultiplied ARGB math.
- **Never too dark**: white keeps at least **55%** of the screen's full brightness (`LEAST_BRIGHT = 0.55`), so everything stays readable. The school's computers log out a session whose screen is too dark, and this stays above that. The tint and Night Light count too: the more Night Light already takes, the less each step of the slider dims, so its end is always the darkest there is. A screen that's darker than that by itself isn't dimmed. The window follows the same rule, but for the moment it takes over or hands back, when both can show for a frame, and on Wayland, where it can't see Night Light.
- **Levels saved before** (`eye_dim_level`, when the slider went on to 75%) are carried over so the screen looks the same; 60% and up become 100%.

### Quick Controls
- **Eyes page** (`Tab::Eyes`, [`src/app/view/eyes.rs`](../src/app/view/eyes.rs)): a card of light, and a line about breaks under it. The whole card is the slider, as the island's pill is: press anywhere on it and slide right to dim more, all the way back to turn dimming off. Taken by its handle it doesn't jump, and an arrow key slides it by 5% while the pointer is on it. Its light takes the colour that's picked: the button in its corner has that colour's name, and shows all six when pressed. **How it works** opens the 20-20-20 rule (`Modal::EyeRuleInfo`, `ask_eyes`), and says that the top bar can be slid too, when it can.
- **Home screen strip** ([`src/app/view/home/mod.rs`](../src/app/view/home/mod.rs)): Live dimming slider and On/Off toggle directly on the Home dashboard, with a click-through link to the full Eyes page.

### On the island
The [island](log-time.md#the-island)'s pill shows Eyes and controls it ([`src/app/desktop_clock/eyes.rs`](../src/app/desktop_clock/eyes.rs)). It stays as wide as it was, over GNOME's clock, and nothing is added beside it.
- **While the screen is dimmed** the pill's glass is lit in the tint's colour, more the darker it is. **While breaks are on** a thin line under the time fills until the next one.
- **Rest the pointer on the time** for a moment, on the top bar, and the hours turn into **Dim 40%** and **Break 12m**. Press there and slide left or right to dim less or more; slid down to nothing it's off, and it remembers the level. The wheel changes it by 5%. A click on **Dim** or **Break** turns that on or off. Move away and the hours are back.
- **A click on the time** still opens the Today card. Tints and how often breaks come stay on the Eyes page.
- **So people know**: the first time dimming or breaks is on, the pill says **Point at the time to dim** once, then turns into the slider by itself for a few seconds (`eye_slider_seen` in `settings.ini`; not for someone who slid it already). Only while the island is on the top bar. **How it works** on the Eyes page says it too.
- Off the top bar the pill shows the light and the line (under its hours) but has no slider: it's dragged to be moved.

---

## 2. 20-20-20 Eye-Break Reminder (`src/eye_comfort/mod.rs`, `src/eye_popup.rs`)

Every **20 minutes** (configurable to **20**, **30**, or **40 min**), look away from the screen for **20 seconds** at an object roughly **20 feet (~6+ meters) away** to relax your eye focusing muscles and restore blinking.

- **A note 30 seconds before, in the island** ([`src/app/desktop_clock/tools.rs`](../src/app/desktop_clock/tools.rs)): while the [island](log-time.md#the-island) can be seen, the warning counts down in its pill, with **Start now** and **Snooze 10 min**. Turn this off under **Settings → Island → Also in the island → Eye breaks**. The break itself always keeps its own window, so it still pulls your eyes off the work.
- **Otherwise, a note in its own window** (`sauron --eye-break dark|light warn` in [`src/eye_popup.rs`](../src/eye_popup.rs)), used when the island is off, hidden by a full-screen app, has stopped drawing, or is asking about a Monitor alert (a note already in the island then moves here): a pill at the top of the screen says "Eye break soon" beside a ring that counts the 30 seconds down, with **Snooze** (10 minutes) and **Start**. It is an override-redirect window, drawn over everything without the window manager, so it never takes the keyboard from what you're typing. The countdown waits on it; when the 30 s are up (or on **Start**) the break window opens.
- **Always-on-top break popup** (`sauron --eye-break dark|light` in [`src/eye_popup.rs`](../src/eye_popup.rs)):
  - Runs as a separate lightweight centered window so reminders reach you even when Sauron is minimized or in the background.
  - Displays a live **20-second countdown** over soft colours that melt into the glass: they bloom as the card opens, drift and swell like slow breaths, and sink away at the end, while each new number rises in (all still with GNOME's animations off). It then auto-closes and resets the next cycle. The 20 seconds begin once the card can be seen.
  - Offers **Done**, and **Later**, which asks how much later: **10 min**, **30 min** or **40 min**. A break you take while breaks are off has only **Done**.
  - Never takes the keyboard, and can be dragged out of the way.
  - Falls back to `notify-send` if spawning the popup fails.
- **Lock-aware auto-pause**: Reuses Sauron's `Log time` screen-lock state (`currently_locked`). Locking your workstation pauses the countdown; staying locked for 20+ seconds automatically resets the timer on unlock.
- **Time away counts only when the screen is locked**: leaving the keyboard and mouse alone doesn't stop the countdown, since reading or watching still strains the eyes. Lock the screen when you walk away.
- **On the Eyes page**: one line has the time left, a ring that fills as the countdown goes, and the switch. It lights up when a break is near, and during it (the break's own window counts the 20 seconds); the card above goes quiet until it ends. Press the line for the rest: **20 min**, **30** and **40** pick how often, **Take a break now** starts one (with breaks off too), and **Put it off** sets when the next one comes. Putting it off while the note before a break is up is kept when that note closes.

---

## 3. Persistence (`settings.ini`)

All Eyes Comfort preferences are saved atomically in `~/.config/sauron/settings.ini`:
- `eye_dim_enabled` (`bool`, default `false`)
- `eye_dim` (`0..=100`, default `40`)
- `eye_tint` (`neutral` | `warm_amber` | `candle` | `cool_blue` | `soft_sage` | `muted_rose`, default `neutral`; a saved tint is kept)
- `eye_tint_strength` (`0..=100`, default `35`)
- `eye_reminder_enabled` (`bool`, default `false`)
- `eye_interval_mins` (`20` | `30` | `40`, default `20`)

---

## Code Map

| File | Responsibility |
| --- | --- |
| [`src/eye_comfort/mod.rs`](../src/eye_comfort/mod.rs) | `EyeTint`, `EyeComfortConfig`, premultiplied ARGB safety clamping (`MAX_DIM_ALPHA`, `LEAST_BRIGHT`), `BreakTimer` state machine, unit tests |
| [`src/eye_comfort/overlay.rs`](../src/eye_comfort/overlay.rs) | The thread that dims the screen (`OverlayHandle`), and the click-through 32-bit ARGB window for where the colour tables can't be used |
| [`src/eye_comfort/gamma.rs`](../src/eye_comfort/gamma.rs) | The dimming through the screen's colour tables, and the helper that puts them back (`--eye-guard`) |
| [`src/overview.rs`](../src/overview.rs) | Hears GNOME's overview open and close, for the dimming and for the island |
| [`src/eye_popup.rs`](../src/eye_popup.rs) | Standalone `--eye-break` always-on-top 20-second break countdown window, and the `warn` note 30 seconds before |
| [`src/app/update/eyes.rs`](../src/app/update/eyes.rs) | `EyesState`, dimming/tint/timer message handlers, and break popup lifecycle |
| [`src/app/desktop_clock/eyes.rs`](../src/app/desktop_clock/eyes.rs), [`paint/eyes.rs`](../src/app/desktop_clock/paint/eyes.rs) | Eyes on the island's pill: what the pointer does there and how it moves, and its drawing |
| [`src/app/desktop_clock/tools.rs`](../src/app/desktop_clock/tools.rs) | The 30-second warning in the island, when the island can be seen |
| [`src/app/view/eyes.rs`](../src/app/view/eyes.rs) | The Eyes page: its words and controls, and how it should look now |
| [`src/app/view/slide.rs`](../src/app/view/slide.rs) | Draws the card of light, and lets it be slid |
| [`src/app/settle.rs`](../src/app/settle.rs) | How the page looks at one moment, and its half-second moves |
| [`src/app/view/home/mod.rs`](../src/app/view/home/mod.rs) | Home dashboard quick Eyes Comfort strip with live dimming slider and toggle |
| [`src/config/parse.rs`](../src/config/parse.rs), [`src/config/serialize.rs`](../src/config/serialize.rs) | INI parsing, clamping, and serialization for `eye_*` settings |
