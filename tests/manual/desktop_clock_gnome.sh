#!/usr/bin/env bash
# Exercise real panel input. A bare Xvfb with a work-area hint misses GNOME's
# overlay, which can intercept every click even while the pill looks correct.
# Run with tests/manual/desktop_clock_gnome.sh target/release/sauron
set -eu
binary=$(realpath "${1:-target/release/sauron}")
test -x "$binary"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
unset DISPLAY WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS SESSION_MANAGER GNOME_KEYRING_CONTROL SSH_AUTH_SOCK XDG_SESSION_ID XDG_SEAT GNOME_SHELL_SESSION_MODE
export HOME="$work" XDG_RUNTIME_DIR="$work/run" XDG_CONFIG_HOME="$work/.config"
export XDG_DATA_HOME="$work/.local/share" XDG_CACHE_HOME="$work/cache" XDG_SESSION_TYPE=x11
export LIBGL_ALWAYS_SOFTWARE=1 GSETTINGS_BACKEND=memory NO_AT_BRIDGE=1 GIO_USE_VFS=local
mkdir -m700 -p "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME/sauron"
cat > "$XDG_CONFIG_HOME/sauron/settings.ini" <<'INI'
[Settings]
settings_version=4
welcome_seen=true
notice_accepted=true
beta_intro_revision=2
news_revision=1
logtime_setup_seen=true
monitoring=false
theme=dark
window_width=1060
window_height=780
INI
chmod 600 "$XDG_CONFIG_HOME/sauron/settings.ini"

# Give Shell its own X server, private session bus and network namespace.
xvfb-run -a -s '-screen 0 1440x900x24 +extension COMPOSITE' \
    unshare -rn dbus-run-session -- bash -seu -- "$binary" <<'TEST'
export DBUS_SYSTEM_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS" ICED_BACKEND=tiny-skia
eval "$(printf %s throwaway | gnome-keyring-daemon --unlock --components=secrets 2>/dev/null)"
gnome-shell --x11 >"$HOME/shell.log" 2>&1 & shell_pid=$!
trap 'if test -n "${app_pid:-}"; then kill "$app_pid" || :; fi; kill "$shell_pid" || :' EXIT
for i in {1..100}; do
    xprop -root _NET_WORKAREA | grep -Eq '= 0, [1-9]' && break
    sleep .1
done
sleep 3
xdotool key Escape
sleep .5
"$1" --settings --foreground & app_pid=$!
pill='Sauron desktop clock'
island='Sauron Log time island'
wait_for_window() {
    for i in {1..60}; do
        if xwininfo -name "$1" 2>/dev/null | grep -q "Map State: $2"; then return; fi
        sleep .1
    done
    xwininfo -root -tree | grep -i Sauron || :
    echo "Expected $1 to be $2" >&2
    exit 1
}
wait_for_window "$pill" IsViewable
sleep .6
# All clicks use screen coordinates so they have to pass through the shell.
# On the top bar the island sits over GNOME's clock, in the middle.
x=720
# A click grows the island into its calendar card.
xdotool mousemove $x 13 click 1
wait_for_window "$island" IsViewable
# Clicking it again keeps the card open.
sleep .4
xdotool click 1
sleep .4
wait_for_window "$island" IsViewable
# A click anywhere else folds it back.
xdotool mousemove 700 450 click 1
wait_for_window "$island" IsUnMapped
# So does moving the pointer away from it.
xdotool mousemove $x 13 click 1
wait_for_window "$island" IsViewable
sleep .4
xdotool mousemove 700 450
wait_for_window "$island" IsUnMapped
# On the top bar it keeps its place: a drag there is just a click.
xdotool mousemove $x 13 mousedown 1 mousemove $((x - 15)) 14 sleep .25 mouseup 1
wait_for_window "$island" IsViewable
echo 'GNOME top-bar clock passed'
TEST
