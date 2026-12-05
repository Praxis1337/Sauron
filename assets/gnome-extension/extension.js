/* Sauron Top Bar — GNOME Shell 42–44 Extension
 *
 * Thin, reactive UI client for Sauron:
 * - Reads live state + user prefs from $XDG_RUNTIME_DIR/sauron/panel.json
 * - Sends interactive actions over $XDG_RUNTIME_DIR/sauron/instance.sock
 */

const { St, Gio, GLib, Clutter } = imports.gi;
const Main = imports.ui.main;
const PanelMenu = imports.ui.panelMenu;
const PopupMenu = imports.ui.popupMenu;
const ByteArray = imports.byteArray;

const UUID = 'sauron-bar@praxis13.github.io';
const STALE_SECS = 60;

function runtimeDir() {
    const base = GLib.get_user_runtime_dir();
    return GLib.build_filenamev([base, 'sauron']);
}

function panelJsonPath() {
    return GLib.build_filenamev([runtimeDir(), 'panel.json']);
}

function socketPath() {
    return GLib.build_filenamev([runtimeDir(), 'instance.sock']);
}

function formatHm(secs) {
    const s = Math.max(0, Math.floor(secs || 0));
    const totalMins = Math.floor(s / 60);
    const h = Math.floor(totalMins / 60);
    const m = totalMins % 60;
    if (h > 0) {
        return `${h}h ${String(m).padStart(2, '0')}m`;
    }
    return `${m}m`;
}

function formatClock(secs) {
    const s = Math.max(0, Math.floor(secs || 0));
    const h = Math.floor(s / 3600);
    const m = Math.floor((s % 3600) / 60);
    const rem = s % 60;
    if (h > 0) {
        return `${h}:${String(m).padStart(2, '0')}:${String(rem).padStart(2, '0')}`;
    }
    return `${String(m).padStart(2, '0')}:${String(rem).padStart(2, '0')}`;
}

function truncate(str, maxLen) {
    if (!str) return '';
    const trimmed = str.trim();
    if (trimmed.length <= maxLen) return trimmed;
    return trimmed.slice(0, maxLen - 1) + '…';
}

function sendCommand(line) {
    try {
        const sockFile = socketPath();
        if (!GLib.file_test(sockFile, GLib.FileTest.EXISTS)) {
            return false;
        }
        const addr = Gio.UnixSocketAddress.new(sockFile);
        const client = new Gio.SocketClient();
        client.set_timeout(1);
        const conn = client.connect(addr, null);
        const out = conn.get_output_stream();
        out.write_all(ByteArray.fromString(line + '\n'), null);
        out.flush(null);
        conn.close(null);
        return true;
    } catch (_e) {
        return false;
    }
}

function launchSauron() {
    if (sendCommand('show')) return;
    try {
        const appInfo = Gio.DesktopAppInfo.new('sauron.desktop');
        if (appInfo) {
            appInfo.launch([], null);
            return;
        }
    } catch (_e) {
        // Fallback below
    }
    try {
        GLib.spawn_command_line_async('sauron');
    } catch (_e) {
        // Ignore if not in PATH
    }
}

class SauronBarController {
    constructor() {
        this._indicator = null;
        this._position = 'right';
        this._state = null;
        this._monitor = null;
        this._monitorSig = 0;
        this._pollId = 0;
        this._menuOpen = false;
    }

    enable() {
        this._mount('right');
        this._watchFile();
        this._reload();
        // Lightweight 5s fallback to detect Sauron exiting or stale panel.json.
        this._pollId = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, 5, () => {
            this._reload();
            return GLib.SOURCE_CONTINUE;
        });
    }

    disable() {
        if (this._pollId) {
            GLib.source_remove(this._pollId);
            this._pollId = 0;
        }
        if (this._monitor) {
            if (this._monitorSig) {
                this._monitor.disconnect(this._monitorSig);
                this._monitorSig = 0;
            }
            this._monitor.cancel();
            this._monitor = null;
        }
        this._unmount();
        this._state = null;
    }

    _mount(position) {
        this._unmount();
        this._position = ['left', 'center', 'right'].includes(position) ? position : 'right';
        this._indicator = new PanelMenu.Button(0.5, 'Sauron Top Bar', false);

        this._barBox = new St.BoxLayout({
            style_class: 'sauron-bar-box',
            y_align: Clutter.ActorAlign.CENTER,
        });
        this._indicator.add_child(this._barBox);

        // Middle-click quick-toggles Start/Pause on the Focus timer.
        this._indicator.connect('button-press-event', (_actor, event) => {
            if (event.get_button() === 2) {
                sendCommand('timer\ttoggle');
                return Clutter.EVENT_STOP;
            }
            return Clutter.EVENT_PROPAGATE;
        });

        this._indicator.menu.connect('open-state-changed', (_menu, isOpen) => {
            this._menuOpen = isOpen;
            if (isOpen) {
                this._rebuildMenu();
            }
        });

        Main.panel.addToStatusArea(UUID, this._indicator, 0, this._position);
    }

    _unmount() {
        if (this._indicator) {
            this._indicator.destroy();
            this._indicator = null;
        }
        this._barBox = null;
    }

    _watchFile() {
        try {
            const dir = Gio.File.new_for_path(runtimeDir());
            this._monitor = dir.monitor_directory(Gio.FileMonitorFlags.NONE, null);
            this._monitorSig = this._monitor.connect('changed', (_mon, file, _other, ev) => {
                if (file && file.get_basename() === 'panel.json') {
                    if (
                        ev === Gio.FileMonitorEvent.CHANGES_DONE_HINT ||
                        ev === Gio.FileMonitorEvent.CREATED ||
                        ev === Gio.FileMonitorEvent.DELETED ||
                        ev === Gio.FileMonitorEvent.MOVED_IN
                    ) {
                        this._reload();
                    }
                }
            });
        } catch (_e) {
            this._monitor = null;
        }
    }

    _reload() {
        const path = panelJsonPath();
        let next = null;
        try {
            if (GLib.file_test(path, GLib.FileTest.EXISTS)) {
                const [ok, bytes] = GLib.file_get_contents(path);
                if (ok && bytes) {
                    const parsed = JSON.parse(ByteArray.toString(bytes));
                    const nowSecs = Math.floor(Date.now() / 1000);
                    if (parsed && parsed.updated_at && nowSecs - parsed.updated_at <= STALE_SECS) {
                        next = parsed;
                    }
                }
            }
        } catch (_e) {
            next = null;
        }

        this._state = next;

        const desiredPos = next && next.prefs && next.prefs.position ? next.prefs.position : this._position;
        if (desiredPos !== this._position && !this._menuOpen) {
            this._mount(desiredPos);
        }

        this._renderTopBar();
        if (this._menuOpen) {
            this._rebuildMenu();
        }
    }

    _renderTopBar() {
        if (!this._barBox) return;
        this._barBox.destroy_all_children();

        const st = this._state;
        if (!st) {
            this._barBox.add_child(new St.Widget({
                style_class: 'sauron-bar-dot sauron-bar-dot-offline',
                y_align: Clutter.ActorAlign.CENTER,
            }));
            this._barBox.add_child(new St.Label({
                text: 'Sauron',
                style_class: 'sauron-bar-text',
                y_align: Clutter.ActorAlign.CENTER,
            }));
            return;
        }

        const prefs = st.prefs || {};
        const lt = st.logtime || {};
        const tm = st.timer || {};
        const pr = st.prayer || null;

        let dotClass = 'sauron-bar-dot';
        if (lt.locked) {
            dotClass += ' sauron-bar-dot-locked';
        } else if (tm.running) {
            dotClass += ' sauron-bar-dot-running';
        }
        this._barBox.add_child(new St.Widget({
            style_class: dotClass,
            y_align: Clutter.ActorAlign.CENTER,
        }));

        const order = Array.isArray(prefs.order) ? prefs.order : ['logtime', 'timer', 'prayer'];
        const parts = [];

        for (const id of order) {
            if (id === 'logtime' && prefs.show_logtime) {
                const today = formatHm(lt.today_secs);
                const left = lt.daily_left_secs > 0 ? `${formatHm(lt.daily_left_secs)} left` : 'goal met';
                const week = `${formatHm(lt.week_secs)}/wk`;
                const mode = prefs.logtime_mode || 'daily';
                let text = today;
                if (mode === 'daily') {
                    text = `${today} · ${left}`;
                } else if (mode === 'full') {
                    text = `${today} · ${left} · ${week}`;
                }
                parts.push({ text, cls: 'sauron-bar-text' });
            } else if (id === 'timer' && prefs.show_timer) {
                const glyph = tm.finished ? '✓' : tm.running ? '▶' : '⏸';
                const clk = tm.finished ? 'Done' : formatClock(tm.shown_secs);
                const mode = prefs.timer_mode || 'clock';
                let text = `${glyph} ${clk}`;
                if (mode === 'with_task' && tm.task_title) {
                    text += ` · ${truncate(tm.task_title, 18)}`;
                }
                const cls = tm.running ? 'sauron-bar-text sauron-bar-timer-running' : 'sauron-bar-text';
                parts.push({ text, cls });
            } else if (id === 'prayer' && prefs.show_prayer && pr && pr.next_name) {
                const mode = prefs.prayer_mode || 'countdown';
                const left = formatHm(pr.left_secs);
                const text = mode === 'full' && pr.at
                    ? `${pr.next_name} ${pr.at} (${left})`
                    : `${pr.next_name} ${left}`;
                parts.push({ text, cls: 'sauron-bar-text' });
            }
        }

        if (parts.length === 0) {
            parts.push({ text: 'Sauron', cls: 'sauron-bar-text' });
        }

        parts.forEach((p, idx) => {
            if (idx > 0) {
                this._barBox.add_child(new St.Label({
                    text: '|',
                    style_class: 'sauron-bar-sep',
                    y_align: Clutter.ActorAlign.CENTER,
                }));
            }
            this._barBox.add_child(new St.Label({
                text: p.text,
                style_class: p.cls,
                y_align: Clutter.ActorAlign.CENTER,
            }));
        });
    }

    _rebuildMenu() {
        if (!this._indicator) return;
        const menu = this._indicator.menu;
        menu.removeAll();

        const st = this._state;
        if (!st) {
            const info = new PopupMenu.PopupMenuItem('Sauron is not running', { reactive: false });
            menu.addMenuItem(info);
            menu.addMenuItem(new PopupMenu.PopupSeparatorMenuItem());
            const openItem = new PopupMenu.PopupMenuItem('Open Sauron');
            openItem.connect('activate', () => launchSauron());
            menu.addMenuItem(openItem);
            return;
        }

        const prefs = st.prefs || {};
        const lt = st.logtime || {};
        const tm = st.timer || {};

        // 1. Log time summary block
        const ltItem = new PopupMenu.PopupBaseMenuItem({ reactive: true });
        const ltBox = new St.BoxLayout({ vertical: true, x_expand: true });
        ltBox.add_child(new St.Label({ text: 'LOG TIME', style_class: 'sauron-menu-section-title' }));
        const leftText = lt.daily_left_secs > 0
            ? `${formatHm(lt.daily_left_secs)} left of ${formatHm(lt.daily_goal_secs)}`
            : `Daily goal met (${formatHm(lt.daily_goal_secs)})`;
        ltBox.add_child(new St.Label({
            text: `Today: ${formatHm(lt.today_secs)}`,
            style_class: 'sauron-menu-value',
        }));
        ltBox.add_child(new St.Label({
            text: `${leftText}  ·  Week: ${formatHm(lt.week_secs)} / ${formatHm(lt.weekly_goal_secs)}`,
            style_class: 'sauron-menu-sub',
        }));
        ltItem.add_child(ltBox);
        ltItem.connect('activate', () => sendCommand('tab\tlogtime'));
        menu.addMenuItem(ltItem);

        menu.addMenuItem(new PopupMenu.PopupSeparatorMenuItem());

        // 2. Focus timer block + live buttons
        const tmHeader = new PopupMenu.PopupBaseMenuItem({ reactive: true });
        const tmBox = new St.BoxLayout({ vertical: true, x_expand: true });
        const modeLabel = (tm.mode || 'sprint').toUpperCase();
        tmBox.add_child(new St.Label({
            text: `FOCUS TIMER · ${modeLabel}`,
            style_class: 'sauron-menu-section-title',
        }));
        tmBox.add_child(new St.Label({
            text: tm.finished ? 'Done' : formatClock(tm.shown_secs),
            style_class: 'sauron-menu-value',
        }));
        if (tm.task_title) {
            tmBox.add_child(new St.Label({
                text: truncate(tm.task_title, 40),
                style_class: 'sauron-menu-sub',
            }));
        }
        tmHeader.add_child(tmBox);
        tmHeader.connect('activate', () => sendCommand('tab\tfocus'));
        menu.addMenuItem(tmHeader);

        const ctrlItem = new PopupMenu.PopupBaseMenuItem({ reactive: false, can_focus: false });
        const btnRow = new St.BoxLayout({ style_class: 'sauron-menu-btn-row', x_expand: true });

        const makeBtn = (label, primary, cmd) => {
            const b = new St.Button({
                label,
                style_class: primary ? 'sauron-menu-btn sauron-menu-btn-primary' : 'sauron-menu-btn',
                can_focus: true,
            });
            b.connect('clicked', () => sendCommand(cmd));
            return b;
        };

        btnRow.add_child(makeBtn(tm.running ? 'Pause' : 'Start', true, 'timer\ttoggle'));
        btnRow.add_child(makeBtn('Reset', false, 'timer\treset'));
        btnRow.add_child(makeBtn('Flow', tm.mode === 'flow', 'timer\tmode\tflow'));
        btnRow.add_child(makeBtn('Sprint', tm.mode === 'sprint', 'timer\tmode\tsprint'));
        btnRow.add_child(makeBtn('Pomo', tm.mode === 'pomodoro', 'timer\tmode\tpomodoro'));
        ctrlItem.add_child(btnRow);
        menu.addMenuItem(ctrlItem);

        menu.addMenuItem(new PopupMenu.PopupSeparatorMenuItem());

        // 3. Quick Customize submenu
        const customMenu = new PopupMenu.PopupSubMenuMenuItem('Customize bar');
        const ltToggle = new PopupMenu.PopupSwitchMenuItem('Show Log time', !!prefs.show_logtime);
        ltToggle.connect('toggled', (_item, val) => sendCommand(`panel\tshow_logtime\t${val}`));
        customMenu.menu.addMenuItem(ltToggle);

        const nextLtMode = prefs.logtime_mode === 'minimal' ? 'daily' : prefs.logtime_mode === 'daily' ? 'full' : 'minimal';
        const ltModeItem = new PopupMenu.PopupMenuItem(`Log time detail: ${prefs.logtime_mode || 'daily'} → ${nextLtMode}`);
        ltModeItem.connect('activate', () => sendCommand(`panel\tlogtime_mode\t${nextLtMode}`));
        customMenu.menu.addMenuItem(ltModeItem);

        const tmToggle = new PopupMenu.PopupSwitchMenuItem('Show Focus timer', !!prefs.show_timer);
        tmToggle.connect('toggled', (_item, val) => sendCommand(`panel\tshow_timer\t${val}`));
        customMenu.menu.addMenuItem(tmToggle);

        const nextTmMode = prefs.timer_mode === 'clock' ? 'with_task' : 'clock';
        const tmModeItem = new PopupMenu.PopupMenuItem(`Timer detail: ${prefs.timer_mode || 'clock'} → ${nextTmMode}`);
        tmModeItem.connect('activate', () => sendCommand(`panel\ttimer_mode\t${nextTmMode}`));
        customMenu.menu.addMenuItem(tmModeItem);

        const nextPos = prefs.position === 'left' ? 'center' : prefs.position === 'center' ? 'right' : 'left';
        const posItem = new PopupMenu.PopupMenuItem(`Bar position: ${prefs.position || 'right'} → ${nextPos}`);
        posItem.connect('activate', () => sendCommand(`panel\tposition\t${nextPos}`));
        customMenu.menu.addMenuItem(posItem);

        const allSettings = new PopupMenu.PopupMenuItem('More top-bar settings…');
        allSettings.connect('activate', () => sendCommand('tab\tsettings'));
        customMenu.menu.addMenuItem(allSettings);

        menu.addMenuItem(customMenu);

        // 4. Open Sauron
        const openItem = new PopupMenu.PopupMenuItem('Open Sauron');
        openItem.connect('activate', () => sendCommand('show'));
        menu.addMenuItem(openItem);
    }
}

let controller = null;

function init() {}

function enable() {
    controller = new SauronBarController();
    controller.enable();
}

function disable() {
    if (controller) {
        controller.disable();
        controller = null;
    }
}
