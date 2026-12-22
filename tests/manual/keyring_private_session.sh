#!/bin/bash
# Manual check of the face-unlock keyring (src/face/keyring.rs) against a real
# Secret Service. Runs only inside a private D-Bus session with its own keyring
# daemon, home and runtime folder, so the real keyring is never touched:
#
#   cargo build --example face_check
#   dbus-run-session -- tests/manual/keyring_private_session.sh "$(mktemp -d)" "$PWD"
#
# Needs gnome-keyring-daemon, gdbus and python3-gi (to save an item the way
# earlier versions did).
set -u
WORK="$1"; REPO="$2"
case "${DBUS_SESSION_BUS_ADDRESS:-}" in
  "") echo "Run this through dbus-run-session." >&2; exit 2 ;;
esac
export HOME="$WORK/home" XDG_RUNTIME_DIR="$WORK/run"
# Every keyring file lands in this throwaway home, whatever the caller set.
export XDG_DATA_HOME="$HOME/.local/share" XDG_CONFIG_HOME="$HOME/.config" XDG_CACHE_HOME="$HOME/.cache"
mkdir -p "$HOME" "$XDG_RUNTIME_DIR"; chmod 700 "$XDG_RUNTIME_DIR"
# No display: nothing in this session may pop up a prompt on the real screen.
unset DISPLAY WAYLAND_DISPLAY GNOME_KEYRING_CONTROL SSH_AUTH_SOCK
eval "$(printf 'throwaway-keyring-pass' | gnome-keyring-daemon --unlock --components=secrets 2>/dev/null)"

RS=("$REPO/target/debug/examples/face_check" keyring)
V="$HOME/.local/share/sauron/vault"; W="$HOME/other-vault"
failed=0
check() {
  if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "FAIL  $1: expected [$2] got [$3]"; failed=1; fi
}
check "nothing saved yet" 'Error: "Set up face unlock in Settings first."' "$("${RS[@]}" read "$V" 2>&1)"

# A password an earlier version saved in the login keyring, as it did (one
# D-Bus connection: a Secret Service session lives only on its own).
python3 -I - "$V" <<'PY'
import sys
from gi.repository import Gio, GLib
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
def call(path, iface, method, args, reply):
    return bus.call_sync("org.freedesktop.secrets", path, iface, method, args,
                         GLib.VariantType(reply), 0, -1, None)
_, session = call("/org/freedesktop/secrets", "org.freedesktop.Secret.Service", "OpenSession",
                  GLib.Variant("(sv)", ("plain", GLib.Variant("s", ""))), "(vo)").unpack()
attributes = {"application": "ScreenGuard", "purpose": "face-unlock", "vault": sys.argv[1]}
properties = {"org.freedesktop.Secret.Item.Label": GLib.Variant("s", "Sauron directory password"),
              "org.freedesktop.Secret.Item.Attributes": GLib.Variant("a{ss}", attributes)}
secret = (session, b"", b"bind\nold-secret", "text/plain")
call("/org/freedesktop/secrets/aliases/default", "org.freedesktop.Secret.Collection", "CreateItem",
     GLib.Variant("(a{sv}(oayays)b)", (properties, secret, True)), "(oo)")
PY
secrets() { gdbus call --session -d org.freedesktop.secrets "$@"; }
in_login() { secrets -o /org/freedesktop/secrets/aliases/default -m org.freedesktop.Secret.Collection.SearchItems "{'purpose': 'face-unlock', 'vault': '$V'}" | grep -o objectpath | wc -l; }
# Sauron's own keyring can't be made (its folder is read-only): the read
# still gets the password, which stays in the login keyring.
chmod a-w "$HOME/.local/share/keyrings"
check "a failed move still reads the old password" $'bind\nold-secret' "$("${RS[@]}" read "$V" 2>/dev/null)"
chmod u+w "$HOME/.local/share/keyrings"
check "a failed move leaves it in the login keyring" "1" "$(in_login)"
# Once it can be made, the password moves and leaves the login keyring.
check "it moves on the next read" $'bind\nold-secret' "$("${RS[@]}" read "$V")"
check "the moved password left the login keyring" "0" "$(in_login)"
check "and reads from Sauron's keyring" $'bind\nold-secret' "$("${RS[@]}" read "$V")"
"${RS[@]}" forget "$V"
printf 'bind\nfirst-secret' | "${RS[@]}" store "$V"
check "store, then read" $'bind\nfirst-secret' "$("${RS[@]}" read "$V")"
printf 'bind\nsecond-secret' | "${RS[@]}" store "$V"
check "a second store replaces the first (one item)" $'bind\nsecond-secret' "$("${RS[@]}" read "$V")"
printf 'other' | "${RS[@]}" store "$W"
check "vaults stay separate" $'bind\nsecond-secret' "$("${RS[@]}" read "$V")"
"${RS[@]}" forget "$V"
check "forget removes it" 'Error: "Set up face unlock in Settings first."' "$("${RS[@]}" read "$V" 2>&1)"
check "other vault untouched" "other" "$("${RS[@]}" read "$W")"
"${RS[@]}" forget "$V"
check "forgetting nothing is fine" "0" "$?"
printf '\0binary\xff' | "${RS[@]}" store "$V"
check "arbitrary bytes round-trip" "$(printf '\0binary\xff' | od -An -tx1)" "$("${RS[@]}" read "$V" | od -An -tx1)"
# The login keyring was reset, so the password of Sauron's own keyring is lost:
# nothing opens it, not even forgetting. A reset starts over, asking nothing.
secrets -o /org/freedesktop/secrets -m org.freedesktop.Secret.Service.Lock \
  "['/org/freedesktop/secrets/collection/Sauron']" >/dev/null
item="$(secrets -o /org/freedesktop/secrets/aliases/default -m org.freedesktop.Secret.Collection.SearchItems "{'purpose': 'keyring-password'}" | grep -o "/org[^']*")"
secrets -o "$item" -m org.freedesktop.Secret.Item.Delete >/dev/null
lost() { "${RS[@]}" "$@" 2>&1 | grep -c "its password is missing"; }
check "without its password the keyring can't be read" "1" "$(lost read "$V")"
check "nor forgotten" "1" "$(lost forget "$V")"
check "nor written" "1" "$(printf x | lost store "$V")"
"${RS[@]}" reset "$V"
check "a reset works" "0" "$?"
check "and deletes the keyring" "0" "$(ls "$HOME/.local/share/keyrings" | grep -c Sauron)"
printf 'bind\nfresh' | "${RS[@]}" store "$V"
check "then it can be set up again" $'bind\nfresh' "$("${RS[@]}" read "$V")"
# The login keyring locked, as after a login password change: Sauron sees it
# without asking for the desktop's dialog, and it stays locked.
check "an open login keyring isn't locked" "false" "$("${RS[@]}" locked)"
secrets -o /org/freedesktop/secrets -m org.freedesktop.Secret.Service.Lock \
  "['/org/freedesktop/secrets/collection/login']" >/dev/null
dbus-monitor --session "interface='org.freedesktop.Secret.Service',member='Unlock'" \
  "interface='org.freedesktop.Secret.Prompt'" >"$WORK/asked" 2>/dev/null &
MONITOR=$!
sleep 1
check "a locked login keyring is seen" "true" "$("${RS[@]}" locked)"
sleep 1
"${RS[@]}" reset "$V"
check "a reset works with it locked" "0 0" "$? $(ls "$HOME/.local/share/keyrings" | grep -c Sauron)"
sleep 1
check "and nothing asked to unlock it" "0" "$(grep -c 'member=\(Unlock\|Prompt\)' "$WORK/asked")"
# The same watch does see a request to unlock.
secrets -o /org/freedesktop/secrets -m org.freedesktop.Secret.Service.Unlock \
  "['/org/freedesktop/secrets/collection/login']" >/dev/null
sleep 1
check "an unlock request would have been seen" "1" "$(grep -c 'member=Unlock' "$WORK/asked")"
kill "$MONITOR"
# Signing in again: a new keyring service, given the login password.
sign_in() {
  kill "$(gdbus call --session -d org.freedesktop.DBus -o / -m org.freedesktop.DBus.GetConnectionUnixProcessID org.freedesktop.secrets | grep -oE '[0-9]+' | tail -1)"
  sleep 1
  printf '%s' "$1" | gnome-keyring-daemon --unlock --components=secrets >/dev/null 2>&1
  sleep 1
}
K="$HOME/.local/share/keyrings"
# An open login keyring is never set aside.
sign_in throwaway-keyring-pass
"${RS[@]}" reset-login </dev/null >/dev/null 2>&1
check "an open login keyring isn't reset" "1 login.keyring" "$? $(ls "$K" | grep '^login')"
printf 'bind\nbefore' | "${RS[@]}" store "$V"
# The login password changed, and the previous one is forgotten.
sign_in new-login-pass
check "after a password change it's locked" "true" "$("${RS[@]}" locked)"
before="$(sha256sum <"$K/login.keyring")"
aside="$("${RS[@]}" reset-login </dev/null)"
check "it can be reset" "0" "$?"
check "the old one is kept as it was" "$before" "$(sha256sum <"$aside")"
check "and Sauron's own keyring is gone" "0" "$(ls "$K" | grep -c Sauron)"
sign_in new-login-pass
check "the next sign-in makes an open one" "false" "$("${RS[@]}" locked)"
printf 'bind\nafter' | "${RS[@]}" store "$V"
check "face unlock can be set up again" $'bind\nafter' "$("${RS[@]}" read "$V")"
check "the backup isn't listed as a keyring" "0" "$(secrets -o /org/freedesktop/secrets -m org.freedesktop.DBus.Properties.Get org.freedesktop.Secret.Service Collections | grep -c backup)"
exit $failed
