#!/bin/bash
# Manual check of the face-unlock keyring (src/face/keyring.rs) against a real
# Secret Service. Runs only inside a private D-Bus session with its own keyring
# daemon, home and runtime folder, so the real keyring is never touched:
#
#   cargo build --example face_check
#   dbus-run-session -- tests/manual/keyring_private_session.sh "$(mktemp -d)" "$PWD"
set -u
WORK="$1"; REPO="$2"
case "${DBUS_SESSION_BUS_ADDRESS:-}" in
  "") echo "Run this through dbus-run-session." >&2; exit 2 ;;
esac
export HOME="$WORK/home" XDG_RUNTIME_DIR="$WORK/run"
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
exit $failed
