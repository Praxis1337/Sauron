#!/bin/bash
# Manual check that a changed saved face is noticed (src/vault/face/guard.rs),
# against a real GNOME Keyring. It starts its own private D-Bus session, with
# its own daemon, home and runtime folder, so the real keyring is never touched:
#
#   cargo build --example face_check
#   tests/manual/face_change_private_session.sh "$(mktemp -d)" "$PWD/target/debug/examples/face_check"
set -u
WORK="$1"; TOOL="$2"
case "$WORK" in /tmp/*) ;; *) echo "The work folder must be in /tmp." >&2; exit 2 ;; esac
if [ "${SAURON_PRIVATE_SESSION:-}" != "$WORK" ]; then
  # The bus itself starts inside the throwaway home: a service it starts by
  # itself must never see the real one.
  mkdir -p "$WORK/home" "$WORK/run"; chmod 700 "$WORK/run"
  H="$WORK/home"
  exec env -i PATH=/usr/bin:/bin LANG=C.UTF-8 USER="$(id -un)" HOME="$H" XDG_RUNTIME_DIR="$WORK/run" \
    XDG_DATA_HOME="$H/.local/share" XDG_CONFIG_HOME="$H/.config" XDG_CACHE_HOME="$H/.cache" \
    ROUNDS="${ROUNDS:-25}" SAURON_PRIVATE_SESSION="$WORK" dbus-run-session -- "$0" "$WORK" "$TOOL"
fi
K="$HOME/.local/share/keyrings"
failed=0
check() {
  if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "FAIL  $1: expected [$2] got [$3]"; failed=1; fi
}
daemon() { gdbus call --session -d org.freedesktop.DBus -o / -m org.freedesktop.DBus.GetConnectionUnixProcessID org.freedesktop.secrets 2>/dev/null | grep -oE '[0-9]+' | tail -1; }
start() {
  printf '%s' "${1:-throwaway}" | gnome-keyring-daemon --unlock --components=secrets >/dev/null 2>&1
  for _ in $(seq 50); do [ -n "$(daemon)" ] && return; sleep 0.1; done
  echo "FAIL  the keyring service didn't start"; exit 1
}
# Until none is left: the bus starts a new one for whoever asks meanwhile.
stop() { local pid; while pid="$(daemon)"; [ -n "$pid" ]; do kill "-${1:-TERM}" "$pid" 2>/dev/null; sleep 0.05; done; }
saved() { timeout 20 "$TOOL" saved "$1" 2>/dev/null; }
password() { timeout 20 "$TOOL" keyring read "$HOME/.local/share/sauron/vault" 2>/dev/null | tail -1; }
# Forget everything, and enroll.
# The vault's folder is there, as Sauron's own setup makes it.
afresh() { mkdir -p -m 700 "$HOME/.local/share/sauron/vault"; chmod 700 "$HOME/.local/share/sauron/vault"; rm -f "$HOME/.local/share/sauron-face/changed"; "$TOOL" keyring reset "$HOME/.local/share/sauron/vault"; saved enroll; }

start
check "nothing saved" "Fine" "$(saved check)"
afresh
check "the enrolled face" "Fine" "$(saved check)"
stop; start
check "after signing in again" "Fine" "$(saved check)"

"$TOOL" saved watch >"$WORK/written" 2>/dev/null & WATCH=$!
sleep 1; : >"$WORK/written"; sleep 0.2
# `watch` appends at its own offset: count what comes from here on.
before="$(grep -ac written "$WORK/written")"
for _ in 1 2 3; do saved check >/dev/null; done
sleep 0.5
check "checking writes nothing, so it never wakes itself" "$before" "$(grep -ac written "$WORK/written")"
saved swap; sleep 0.5
now="$(grep -ac written "$WORK/written")"
check "a swap wakes the watch" "yes" "$([ "$now" -gt "$before" ] && echo yes)"
kill "$WATCH"
check "a swapped face" "Changed" "$(saved check)"
check "its password is gone" "" "$(password)"
check "and it's logged once" "1" "$(saved check >/dev/null; grep -c FACE_CHANGED "$(find "$HOME" -name '*audit*' -type f | head -1)")"
stop; start
check "still so after signing in again" "Changed" "$(saved check)"

afresh; saved drop
check "a face removed beside its password" "Changed" "$(saved check)"
afresh; saved older
check "a password saved by an earlier version" "Fine" "$(saved check)"
check "is saved anew" "v2" "$("$TOOL" keyring read "$HOME/.local/share/sauron/vault" | head -c 2)"
saved swap
check "and tells a swap from then on" "Changed" "$(saved check)"

# The whole keyring file put back from a copy: an old state, not a swap.
afresh; stop; cp "$K"/Sauron*.keyring "$WORK/copy"; start; saved learn; stop
cp "$WORK/copy" "$(ls "$K"/Sauron*.keyring | head -1)"; start
check "the keyring file from an earlier copy" "Fine" "$(saved check)"
check "keeps the password" "secret" "$(password)"
# A second copy beside it.
stop; cp "$WORK/copy" "$K/Sauron_7.keyring"; start
check "a stray copy of the keyring file is no change" "no" "$([ "$(saved check)" = Changed ] && echo yes || echo no)"
stop; rm "$K/Sauron_7.keyring"; start

# A locked login keyring: later, and nobody is asked.
stop; start another-password
check "a locked keyring is looked at later" "Later" "$(saved check)"
check "and nothing was decided" "no" "$([ -e "$HOME/.local/share/sauron-face/changed" ] && echo yes || echo no)"
stop; start
check "unlocked again" "Fine" "$(saved check)"
stop
check "no keyring service at all" "no" "$([ "$(timeout 30 "$TOOL" saved check 2>/dev/null)" = Changed ] && echo yes || echo no)"
# The bus started one by itself, which nobody unlocked.
stop; start

# The keyring service, and Sauron, killed at any moment of learning a look.
bad=0
for i in $(seq "${ROUNDS:-25}"); do
  timeout 20 "$TOOL" saved learn >/dev/null 2>&1 & JOB=$!
  sleep "0.0$((RANDOM % 9))$((RANDOM % 10))"
  if [ $((i % 2)) = 0 ]; then pkill -9 -P "$JOB"; else stop KILL; fi
  wait "$JOB" 2>/dev/null
  # The bus may have started a service by itself, which nobody unlocked.
  stop; start
  found="$(saved check)"
  [ "$found" = Fine ] && [ "$(password)" = secret ] || { bad=$((bad + 1)); echo "      round $i: $found, password [$(password)]"; afresh; }
done
check "killed ${ROUNDS:-25} times while learning a look" "0" "$bad"
stop
exit $failed
