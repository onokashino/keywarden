#!/bin/sh
# Try keywarden-wallet without touching your own Keywarden: a throwaway vault, daemon and home
# directory under a temp dir, removed on exit. Needs a Wayland session, internet access (Tor)
# and debug binaries: cargo build -p keywarden-daemon -p keywarden-cli -p keywarden-wallet
#
# The master password of the throwaway vault is "demo": the wallet asks for it to unlock
# and before it shows a seed phrase.
# SEED="twelve words ..." sh scripts/wallet-demo.sh   # watch your own phrase instead of the test one
set -eu
B=${BIN:-${CARGO_TARGET_DIR:-target}/debug}
SEED=${SEED:-legal winner thank year wave sausage worth useful legal winner thank yellow}
WL=${WAYLAND_DISPLAY:?needs a Wayland session}
case $WL in /*) ;; *) WL=$XDG_RUNTIME_DIR/$WL ;; esac

# DEMO_DIR=path keeps the vault between runs (wallets you create, test coins you received);
# without it everything lives in a temp dir that is removed on exit
if [ -n "${DEMO_DIR:-}" ]; then D=$DEMO_DIR; KEEP=1; else D=$(mktemp -d); KEEP=; fi
mkdir -p "$D/run" "$D/home" "$D/config/keywarden"
chmod 700 "$D" "$D/run"
export WAYLAND_DISPLAY="$WL" XDG_RUNTIME_DIR="$D/run" HOME="$D/home" XDG_CONFIG_HOME="$D/config"
# no tray icon, keyring or notifications from the demo daemon in the real session
unset DBUS_SESSION_BUS_ADDRESS XDG_DATA_HOME XDG_CACHE_HOME XDG_STATE_HOME KEYWARDEN_PROFILE
[ -f "$D/config/keywarden/config.toml" ] ||
  printf 'database = "%s"\ntray = false\ncheck_updates = false\nssh_agent = false\n' "$D/demo.kdbx" \
    > "$D/config/keywarden/config.toml"

"$B/keywardend" 2>"$D/daemon.log" &
DPID=$!
trap 'kill $DPID 2>/dev/null || true; [ -n "$KEEP" ] || rm -rf "$D"' EXIT
for i in $(seq 50); do [ -S "$D/run/keywarden/daemon.sock" ] && break; sleep 0.1; done
if [ ! -f "$D/demo.kdbx" ]; then
  echo demo | "$B/kw" new --password-stdin "$D/demo.kdbx" >/dev/null
  "$B/kw" add --type wallet --title "Demo wallet" --field "Seed=$SEED" >/dev/null
  # start locked: the wallet asks for the master password itself
  "$B/kw" lock >/dev/null
fi
"$B/keywarden-wallet"
