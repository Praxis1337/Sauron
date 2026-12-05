#!/usr/bin/python3
"""Standalone GTK 3 floating top-bar pill for Sauron.

Works on every Linux desktop — including locked-down GNOME desktops where
`/org/gnome/shell/enabled-extensions` is restricted by system policy.
Reads live state from `$XDG_RUNTIME_DIR/sauron/panel.json` and sends actions
back to Sauron over `$XDG_RUNTIME_DIR/sauron/instance.sock`.
"""

import argparse
import json
import os
import socket
import sys
import time
from pathlib import Path

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, Gio, GLib, Gtk  # noqa: E402

APP_ID = "io.github.praxis13.SauronBar"


def runtime_dir() -> Path:
    base = os.environ.get("XDG_RUNTIME_DIR") or f"/run/user/{os.getuid()}"
    return Path(base) / "sauron"


def state_path() -> Path:
    return runtime_dir() / "panel.json"


def sock_path() -> Path:
    return runtime_dir() / "instance.sock"


def send_command(line: str) -> bool:
    try:
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
            s.settimeout(0.6)
            s.connect(str(sock_path()))
            s.sendall((line + "\n").encode("utf-8"))
        return True
    except OSError:
        return False


def fmt_hm(secs: int) -> str:
    mins = max(0, int(secs) // 60)
    h, m = divmod(mins, 60)
    return f"{h}h {m:02d}m" if h > 0 else f"{m}m"


def fmt_clock(secs: int) -> str:
    s = max(0, int(secs))
    h, rem = divmod(s, 3600)
    m, sec = divmod(rem, 60)
    if h > 0:
        return f"{h}:{m:02d}:{sec:02d}"
    return f"{m:02d}:{sec:02d}"


def truncate(text: str, limit: int = 20) -> str:
    text = (text or "").strip()
    if len(text) <= limit:
        return text
    return text[: max(1, limit - 1)].rstrip() + "…"


def pid_alive(pid: int) -> bool:
    if pid <= 0:
        return True
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


CSS = b"""
.sauron-win {
    background-color: transparent;
}
.sauron-pill {
    background-color: rgba(28, 26, 24, 0.92);
    color: #e8e3dc;
    border-radius: 12px;
    border: 1px solid rgba(255, 255, 255, 0.12);
    padding: 0px 8px 0px 5px;
    min-height: 22px;
}
.sauron-pill.running {
    border-color: rgba(224, 120, 78, 0.65);
}
.sauron-pill.locked {
    border-color: rgba(212, 163, 89, 0.55);
}
.sauron-grip {
    color: rgba(232, 227, 220, 0.36);
    font-size: 10px;
    padding: 0 3px 0 1px;
}
.sauron-dot {
    font-size: 8px;
    padding: 0 4px 0 0;
}
.sauron-dot.active { color: #64b578; }
.sauron-dot.running { color: #e0784e; }
.sauron-dot.locked { color: #d4a359; }
.sauron-dot.offline { color: #6b6660; }
.sauron-pill-btn {
    background: transparent;
    border: none;
    box-shadow: none;
    padding: 1px 3px;
    min-height: 0;
    min-width: 0;
    color: #e8e3dc;
}
.sauron-pill-btn:hover {
    color: #ffffff;
}
.sauron-pill-text {
    font-weight: 600;
    font-size: 12px;
    font-feature-settings: "tnum";
}
.sauron-pop-win {
    background-color: transparent;
}
.sauron-pop-card {
    background-color: rgba(24, 22, 20, 0.97);
    color: #e8e3dc;
    border-radius: 14px;
    border: 1px solid rgba(255, 255, 255, 0.13);
    padding: 12px 14px;
}
.sauron-section {
    color: #9a938b;
    font-size: 10.5px;
    font-weight: 700;
    letter-spacing: 0.6px;
}
.sauron-big {
    color: #f3efe9;
    font-size: 15px;
    font-weight: 700;
    font-feature-settings: "tnum";
}
.sauron-muted {
    color: #a69f96;
    font-size: 11.5px;
}
.sauron-sep {
    background-color: rgba(255, 255, 255, 0.09);
    min-height: 1px;
}
.sauron-btn {
    background: rgba(255, 255, 255, 0.07);
    color: #e8e3dc;
    border: 1px solid rgba(255, 255, 255, 0.10);
    border-radius: 8px;
    padding: 4px 9px;
    font-size: 11.5px;
    min-height: 0;
}
.sauron-btn:hover {
    background: rgba(255, 255, 255, 0.13);
}
.sauron-btn.accent {
    background: rgba(224, 120, 78, 0.24);
    border-color: rgba(224, 120, 78, 0.65);
    color: #ffcdb7;
    font-weight: 600;
}
.sauron-btn.active {
    background: rgba(100, 181, 120, 0.22);
    border-color: rgba(100, 181, 120, 0.55);
    color: #d6f5de;
    font-weight: 600;
}
"""


class SauronBarApp(Gtk.Application):
    def __init__(self, parent_pid: int):
        super().__init__(application_id=APP_ID)
        self.parent_pid = parent_pid
        self.window = None
        self.popover = None
        self.monitor = None
        self.state = None
        self.last_position = None
        self.user_dragged = False
        self.drag_offset = None
        self.updating_ui = False

    def do_activate(self):
        if self.window is not None:
            self.window.show_all()
            return
        self.hold()

        screen = Gdk.Screen.get_default()
        css = Gtk.CssProvider()
        css.load_from_data(CSS)
        Gtk.StyleContext.add_provider_for_screen(
            screen, css, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION
        )

        # --- Top-bar overlay pill (override-redirect POPUP) ---
        # Using WindowType.POPUP bypasses Mutter's workarea clamping and
        # workspace/overview hiding, so the pill sits cleanly inside the
        # 27px GNOME top bar and stays visible across Super & workspaces.
        win = Gtk.Window(type=Gtk.WindowType.POPUP)
        win.set_title("Sauron Bar")
        win.set_decorated(False)
        win.set_resizable(False)
        win.set_keep_above(True)
        win.set_skip_taskbar_hint(True)
        win.set_skip_pager_hint(True)
        visual = screen.get_rgba_visual()
        if visual is not None:
            win.set_visual(visual)
        win.get_style_context().add_class("sauron-win")
        win.connect("destroy", self.on_destroy)
        self.window = win

        self.pill_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=2)
        self.pill_box.get_style_context().add_class("sauron-pill")
        win.add(self.pill_box)

        grip_box = Gtk.EventBox()
        grip_box.add_events(
            Gdk.EventMask.BUTTON_PRESS_MASK
            | Gdk.EventMask.BUTTON_RELEASE_MASK
            | Gdk.EventMask.POINTER_MOTION_MASK
        )
        grip = Gtk.Label(label="⋮⋮")
        grip.get_style_context().add_class("sauron-grip")
        grip_box.add(grip)
        grip_box.set_tooltip_text("Drag along the top bar or anywhere on screen")
        grip_box.connect("button-press-event", self.on_drag_press)
        grip_box.connect("motion-notify-event", self.on_drag_motion)
        grip_box.connect("button-release-event", self.on_drag_release)
        self.pill_box.pack_start(grip_box, False, False, 0)

        self.dot = Gtk.Label(label="●")
        self.dot.get_style_context().add_class("sauron-dot")
        self.dot.get_style_context().add_class("offline")
        self.pill_box.pack_start(self.dot, False, False, 0)

        self.pill_btn = Gtk.ToggleButton()
        self.pill_btn.set_relief(Gtk.ReliefStyle.NONE)
        self.pill_btn.get_style_context().add_class("sauron-pill-btn")
        self.pill_btn.set_tooltip_text(
            "Left-click for details & controls · Middle-click to toggle Focus timer"
        )
        self.pill_label = Gtk.Label(label="Sauron")
        self.pill_label.get_style_context().add_class("sauron-pill-text")
        self.pill_btn.add(self.pill_label)
        self.pill_btn.connect("toggled", self.on_pill_toggled)
        self.pill_btn.connect("button-press-event", self.on_pill_button_press)
        self.pill_box.pack_start(self.pill_btn, True, True, 0)

        # --- Floating popover ---
        pop = Gtk.Window(type=Gtk.WindowType.TOPLEVEL)
        pop.set_title("Sauron Controls")
        pop.set_decorated(False)
        pop.set_resizable(False)
        pop.set_skip_taskbar_hint(True)
        pop.set_skip_pager_hint(True)
        pop.set_keep_above(True)
        pop.stick()
        pop.set_type_hint(Gdk.WindowTypeHint.UTILITY)
        if visual is not None:
            pop.set_visual(visual)
        pop.get_style_context().add_class("sauron-pop-win")
        pop.connect("key-press-event", self.on_pop_key)
        pop.connect("focus-out-event", self.on_pop_focus_out)
        pop.connect("delete-event", lambda *_: self.hide_popover() or True)
        self.popover = pop

        card = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        card.set_size_request(310, -1)
        card.get_style_context().add_class("sauron-pop-card")
        pop.add(card)

        # Log time section
        lt_hdr = Gtk.Label(label="LOG TIME", xalign=0)
        lt_hdr.get_style_context().add_class("sauron-section")
        card.pack_start(lt_hdr, False, False, 0)

        self.lt_primary = Gtk.Label(label="—", xalign=0)
        self.lt_primary.get_style_context().add_class("sauron-big")
        card.pack_start(self.lt_primary, False, False, 0)

        self.lt_secondary = Gtk.Label(label="Waiting for Sauron…", xalign=0)
        self.lt_secondary.get_style_context().add_class("sauron-muted")
        card.pack_start(self.lt_secondary, False, False, 0)

        card.pack_start(self.make_sep(), False, False, 2)

        # Focus timer section
        tm_hdr = Gtk.Label(label="FOCUS TIMER", xalign=0)
        tm_hdr.get_style_context().add_class("sauron-section")
        card.pack_start(tm_hdr, False, False, 0)

        self.tm_primary = Gtk.Label(label="25:00", xalign=0)
        self.tm_primary.get_style_context().add_class("sauron-big")
        card.pack_start(self.tm_primary, False, False, 0)

        self.tm_task = Gtk.Label(label="", xalign=0)
        self.tm_task.get_style_context().add_class("sauron-muted")
        card.pack_start(self.tm_task, False, False, 0)

        tm_actions = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        self.btn_toggle = self.make_btn("Start", lambda *_: send_command("timer toggle"))
        self.btn_reset = self.make_btn("Reset", lambda *_: send_command("timer reset"))
        tm_actions.pack_start(self.btn_toggle, True, True, 0)
        tm_actions.pack_start(self.btn_reset, True, True, 0)
        card.pack_start(tm_actions, False, False, 0)

        tm_modes = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        self.mode_btns = {}
        for key, label in (("flow", "Flow"), ("sprint", "Sprint"), ("pomodoro", "Pomo")):
            b = self.make_btn(label, lambda _w, m=key: send_command(f"timer mode {m}"))
            self.mode_btns[key] = b
            tm_modes.pack_start(b, True, True, 0)
        card.pack_start(tm_modes, False, False, 0)

        # Optional Prayer section (shown once populated)
        self.prayer_sep = self.make_sep()
        card.pack_start(self.prayer_sep, False, False, 2)
        self.prayer_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
        pr_hdr = Gtk.Label(label="NEXT PRAYER", xalign=0)
        pr_hdr.get_style_context().add_class("sauron-section")
        self.prayer_text = Gtk.Label(label="", xalign=0)
        self.prayer_text.get_style_context().add_class("sauron-big")
        self.prayer_box.pack_start(pr_hdr, False, False, 0)
        self.prayer_box.pack_start(self.prayer_text, False, False, 0)
        card.pack_start(self.prayer_box, False, False, 0)

        card.pack_start(self.make_sep(), False, False, 2)

        # Customize bar expander
        exp = Gtk.Expander(label="Customize bar")
        exp_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        exp_box.set_margin_top(6)
        exp.add(exp_box)

        # Widget visibility toggles
        vis_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        self.btn_vis_lt = self.make_btn("Log time", self.on_toggle_vis_lt)
        self.btn_vis_tm = self.make_btn("Timer", self.on_toggle_vis_tm)
        vis_row.pack_start(self.btn_vis_lt, True, True, 0)
        vis_row.pack_start(self.btn_vis_tm, True, True, 0)
        exp_box.pack_start(vis_row, False, False, 0)

        # Log time detail modes
        lt_m_lbl = Gtk.Label(label="Log time detail", xalign=0)
        lt_m_lbl.get_style_context().add_class("sauron-muted")
        exp_box.pack_start(lt_m_lbl, False, False, 0)
        lt_m_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        self.lt_mode_btns = {}
        for key, label in (("minimal", "Minimal"), ("daily", "Daily"), ("full", "Full")):
            b = self.make_btn(
                label, lambda _w, m=key: send_command(f"panel logtime_mode {m}")
            )
            self.lt_mode_btns[key] = b
            lt_m_row.pack_start(b, True, True, 0)
        exp_box.pack_start(lt_m_row, False, False, 0)

        # Timer detail modes
        tm_m_lbl = Gtk.Label(label="Timer detail", xalign=0)
        tm_m_lbl.get_style_context().add_class("sauron-muted")
        exp_box.pack_start(tm_m_lbl, False, False, 0)
        tm_m_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        self.tm_mode_btns = {}
        for key, label in (("clock", "Clock"), ("with_task", "With task")):
            b = self.make_btn(
                label, lambda _w, m=key: send_command(f"panel timer_mode {m}")
            )
            self.tm_mode_btns[key] = b
            tm_m_row.pack_start(b, True, True, 0)
        exp_box.pack_start(tm_m_row, False, False, 0)

        # Position
        pos_lbl = Gtk.Label(label="Top position", xalign=0)
        pos_lbl.get_style_context().add_class("sauron-muted")
        exp_box.pack_start(pos_lbl, False, False, 0)
        pos_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        self.pos_btns = {}
        for key, label in (("left", "Left"), ("center", "Center"), ("right", "Right")):
            b = self.make_btn(label, lambda _w, p=key: self.on_pick_pos(p))
            self.pos_btns[key] = b
            pos_row.pack_start(b, True, True, 0)
        exp_box.pack_start(pos_row, False, False, 0)

        card.pack_start(exp, False, False, 0)
        card.pack_start(self.make_sep(), False, False, 2)

        # Footer buttons
        footer = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        open_btn = self.make_btn("Open Sauron", lambda *_: self.on_open_sauron())
        hide_btn = self.make_btn("Hide bar", lambda *_: self.on_hide_bar())
        footer.pack_start(open_btn, True, True, 0)
        footer.pack_start(hide_btn, True, True, 0)
        card.pack_start(footer, False, False, 0)

        win.show_all()
        self.prayer_sep.hide()
        self.prayer_box.hide()

        self.setup_monitor()
        self.reload_state()
        GLib.idle_add(self.snap_to_position)
        GLib.timeout_add_seconds(2, self.watchdog_tick)

    def make_sep(self):
        sep = Gtk.Box()
        sep.get_style_context().add_class("sauron-sep")
        return sep

    def make_btn(self, label, cb):
        b = Gtk.Button(label=label)
        b.get_style_context().add_class("sauron-btn")
        b.connect("clicked", cb)
        return b

    def set_btn_class(self, btn, cls: str, enabled: bool):
        ctx = btn.get_style_context()
        if enabled:
            ctx.add_class(cls)
        else:
            ctx.remove_class(cls)

    def setup_monitor(self):
        # Monitor the runtime *directory* rather than the file itself:
        # Sauron updates panel.json via atomic rename(tmp, panel.json), which
        # emits DELETED on a single-file monitor and replaces the inode.
        rdir = state_path().parent
        rdir.mkdir(parents=True, exist_ok=True)
        gdir = Gio.File.new_for_path(str(rdir))
        self.monitor = gdir.monitor_directory(Gio.FileMonitorFlags.NONE, None)
        self.monitor.connect("changed", self.on_file_changed)

    def on_file_changed(self, _mon, file_, other_file, event):
        names = {
            f.get_basename()
            for f in (file_, other_file)
            if f is not None
        }
        if "panel.json" not in names:
            return
        if event in (
            Gio.FileMonitorEvent.CHANGED,
            Gio.FileMonitorEvent.CHANGES_DONE_HINT,
            Gio.FileMonitorEvent.CREATED,
            Gio.FileMonitorEvent.MOVED_IN,
            Gio.FileMonitorEvent.RENAMED,
        ):
            self.reload_state()

    def watchdog_tick(self) -> bool:
        if not pid_alive(self.parent_pid):
            self.quit()
            return False
        if not state_path().exists():
            self.quit()
            return False
        self.reload_state()
        return True

    def on_drag_press(self, _widget, event):
        if event.button == 1 and self.window is not None:
            self.user_dragged = True
            self.hide_popover()
            wx, wy = self.window.get_position()
            self.drag_offset = (int(event.x_root) - wx, int(event.y_root) - wy)
            return True
        return False

    def on_drag_motion(self, _widget, event):
        if self.drag_offset is not None and self.window is not None:
            dx, dy = self.drag_offset
            self.window.move(int(event.x_root) - dx, int(event.y_root) - dy)
            return True
        return False

    def on_drag_release(self, _widget, event):
        if event.button == 1 and self.drag_offset is not None:
            self.drag_offset = None
            return True
        return False

    def on_pill_button_press(self, _widget, event):
        if event.button == 2:
            send_command("timer toggle")
            return True
        return False

    def on_pill_toggled(self, btn):
        if self.updating_ui:
            return
        if btn.get_active():
            self.show_popover()
        else:
            self.popover.hide()

    def show_popover(self):
        if self.popover is None or self.window is None:
            return
        self.popover.show_all()
        if not (self.state and self.state.get("prayer")):
            self.prayer_sep.hide()
            self.prayer_box.hide()
        self.popover.resize(1, 1)
        wx, wy = self.window.get_position()
        ww, wh = self.window.get_size()
        pw, ph = self.popover.get_size()
        area = self.monitor_workarea()
        px = max(area.x + 8, min(wx + (ww - pw) // 2, area.x + area.width - pw - 8))
        py = max(area.y + 4, min(wy + wh + 6, area.y + area.height - ph - 8))
        self.popover.move(px, py)
        self.popover.present()

    def hide_popover(self):
        if self.popover is not None:
            self.popover.hide()
        if self.pill_btn is not None and self.pill_btn.get_active():
            self.updating_ui = True
            self.pill_btn.set_active(False)
            self.updating_ui = False

    def on_pop_key(self, _win, event):
        if event.keyval == Gdk.KEY_Escape:
            self.hide_popover()
            return True
        return False

    def on_pop_focus_out(self, _win, _event):
        self.hide_popover()
        return False

    def on_toggle_vis_lt(self, _btn):
        cur = bool((self.state or {}).get("prefs", {}).get("show_logtime", True))
        send_command(f"panel show_logtime {'false' if cur else 'true'}")

    def on_toggle_vis_tm(self, _btn):
        cur = bool((self.state or {}).get("prefs", {}).get("show_timer", True))
        send_command(f"panel show_timer {'false' if cur else 'true'}")

    def on_pick_pos(self, pos: str):
        self.user_dragged = False
        send_command(f"panel position {pos}")

    def on_open_sauron(self):
        self.hide_popover()
        send_command("tab home")

    def on_hide_bar(self):
        self.hide_popover()
        send_command("panel enabled false")
        self.quit()

    def on_destroy(self, *_):
        if self.monitor is not None:
            self.monitor.cancel()
        if self.popover is not None:
            self.popover.destroy()

    def primary_monitor(self):
        display = Gdk.Display.get_default()
        monitor = None
        if self.window is not None and self.window.get_window() is not None:
            monitor = display.get_monitor_at_window(self.window.get_window())
        if monitor is None:
            monitor = display.get_primary_monitor() or display.get_monitor(0)
        return monitor

    def monitor_workarea(self):
        return self.primary_monitor().get_workarea()

    def snap_to_position(self) -> bool:
        if self.window is None or self.user_dragged:
            return False
        pos = (self.state or {}).get("prefs", {}).get("position", "right")
        mon = self.primary_monitor()
        geom = mon.get_geometry()
        area = mon.get_workarea()
        ww, wh = self.window.get_size()
        top_bar_h = max(0, area.y - geom.y)
        if top_bar_h >= 20:
            # Sit directly inside the GNOME top bar, avoiding Activities (far left),
            # the centered clock, and the system tray (far right).
            y = geom.y + max(0, (top_bar_h - wh) // 2)
            if pos == "left":
                x = geom.x + 190
            elif pos == "center":
                x = geom.x + (geom.width // 2) + 120
            else:
                x = geom.x + geom.width - ww - 230
        else:
            y = area.y + 6
            if pos == "left":
                x = area.x + 12
            elif pos == "center":
                x = area.x + (area.width - ww) // 2
            else:
                x = area.x + area.width - ww - 12
        x = max(geom.x + 4, min(x, geom.x + geom.width - ww - 4))
        self.window.move(x, y)
        return False

    def reload_state(self):
        try:
            raw = state_path().read_text(encoding="utf-8")
            data = json.loads(raw)
        except (OSError, json.JSONDecodeError):
            return

        self.state = data
        prefs = data.get("prefs") or {}
        if prefs.get("enabled") is False:
            self.quit()
            return

        lt = data.get("logtime") or {}
        tm = data.get("timer") or {}
        pr = data.get("prayer")

        # Update pill text
        parts = []
        order = prefs.get("order") or ["logtime", "timer", "prayer"]
        for widget in order:
            if widget == "logtime" and prefs.get("show_logtime", True):
                today = fmt_hm(lt.get("today_secs", 0))
                left = int(lt.get("daily_left_secs", 0))
                left_txt = "✓" if left == 0 else f"{fmt_hm(left)} left"
                mode = prefs.get("logtime_mode", "daily")
                if mode == "minimal":
                    parts.append(today)
                elif mode == "full":
                    wk = fmt_hm(lt.get("week_secs", 0))
                    parts.append(f"{today} · {left_txt} · {wk}/wk")
                else:
                    parts.append(f"{today} · {left_txt}")
            elif widget == "timer" and prefs.get("show_timer", True):
                running = bool(tm.get("running", False))
                icon = "▶" if running else "⏸"
                clock = fmt_clock(tm.get("shown_secs", 0))
                if prefs.get("timer_mode") == "with_task" and tm.get("task_title"):
                    parts.append(f"{icon} {clock} · {truncate(tm['task_title'], 18)}")
                else:
                    parts.append(f"{icon} {clock}")
            elif widget == "prayer" and prefs.get("show_prayer", False) and pr:
                name = pr.get("next_name", "")
                in_m = fmt_hm(pr.get("in_secs", 0))
                if prefs.get("prayer_mode") == "full" and pr.get("next_time"):
                    parts.append(f"{name} {pr['next_time']} ({in_m})")
                elif name:
                    parts.append(f"{name} {in_m}")

        self.pill_label.set_text("  |  ".join(parts) if parts else "Sauron")

        # Dot & pill border state
        stale = (time.time() - float(data.get("updated_at", 0))) > 60
        running = bool(tm.get("running", False))
        locked = bool(lt.get("locked", False))

        dot_ctx = self.dot.get_style_context()
        for c in ("active", "running", "locked", "offline"):
            dot_ctx.remove_class(c)
        pill_ctx = self.pill_box.get_style_context()
        pill_ctx.remove_class("running")
        pill_ctx.remove_class("locked")

        if stale:
            dot_ctx.add_class("offline")
        elif running:
            dot_ctx.add_class("running")
            pill_ctx.add_class("running")
        elif locked:
            dot_ctx.add_class("locked")
            pill_ctx.add_class("locked")
        else:
            dot_ctx.add_class("active")

        # Update popover details
        today_s = fmt_hm(lt.get("today_secs", 0))
        goal_s = fmt_hm(lt.get("daily_goal_secs", 0))
        left_s = int(lt.get("daily_left_secs", 0))
        week_s = fmt_hm(lt.get("week_secs", 0))
        wgoal_s = fmt_hm(lt.get("weekly_goal_secs", 0))
        self.lt_primary.set_text(
            f"{today_s}  /  {goal_s}" + ("  ✓" if left_s == 0 else "")
        )
        sub_bits = [
            "Daily goal reached" if left_s == 0 else f"{fmt_hm(left_s)} left today",
            f"Week: {week_s} / {wgoal_s}",
        ]
        if locked:
            sub_bits.append("Locked")
        self.lt_secondary.set_text(" · ".join(sub_bits))

        # Timer popover
        self.tm_primary.set_text(
            f"{'▶' if running else '⏸'}  {fmt_clock(tm.get('shown_secs', 0))}"
        )
        task_title = (tm.get("task_title") or "").strip()
        self.tm_task.set_text(
            task_title if task_title else "No task attached"
        )
        self.btn_toggle.set_label("Pause" if running else "Start")
        self.set_btn_class(self.btn_toggle, "accent", running)

        cur_tm_mode = tm.get("mode", "sprint")
        for key, b in self.mode_btns.items():
            self.set_btn_class(b, "accent", key == cur_tm_mode)

        # Prayer popover
        if pr and pr.get("next_name"):
            self.prayer_text.set_text(
                f"{pr['next_name']} · {pr.get('next_time', '')} ({fmt_hm(pr.get('in_secs', 0))})"
            )
            self.prayer_sep.show()
            self.prayer_box.show()
        else:
            self.prayer_sep.hide()
            self.prayer_box.hide()

        # Customize highlights
        self.set_btn_class(self.btn_vis_lt, "active", bool(prefs.get("show_logtime", True)))
        self.set_btn_class(self.btn_vis_tm, "active", bool(prefs.get("show_timer", True)))
        cur_lt_mode = prefs.get("logtime_mode", "daily")
        for key, b in self.lt_mode_btns.items():
            self.set_btn_class(b, "active", key == cur_lt_mode)
        cur_tbar_mode = prefs.get("timer_mode", "clock")
        for key, b in self.tm_mode_btns.items():
            self.set_btn_class(b, "active", key == cur_tbar_mode)
        cur_pos = prefs.get("position", "right")
        for key, b in self.pos_btns.items():
            self.set_btn_class(b, "active", key == cur_pos)

        # Resize & snap when position changes or width shifts while anchored
        self.window.resize(1, 1)
        if cur_pos != self.last_position:
            self.last_position = cur_pos
            self.user_dragged = False
            GLib.idle_add(self.snap_to_position)
        elif not self.user_dragged:
            GLib.idle_add(self.snap_to_position)


def main() -> int:
    parser = argparse.ArgumentParser(description="Sauron floating desktop bar")
    parser.add_argument("--parent-pid", type=int, default=0)
    args, unknown = parser.parse_known_args()
    app = SauronBarApp(parent_pid=args.parent_pid)
    return app.run([sys.argv[0], *unknown])


if __name__ == "__main__":
    raise SystemExit(main())
