#!/bin/sh
# Try keywarden-qt without touching your own Keywarden: a throwaway daemon with a vault of
# 1500 entries (master password "demo") under DEMO_DIR, on its own socket.
# WALLET=1 sh qt/demo.sh opens the wallet window on the same vault.
# Needs: cargo build -p keywarden-daemon -p keywarden-cli; cmake -S qt -B target/qt && cmake --build target/qt
set -eu
cd "$(dirname "$0")/.."
B=${BIN:-target/debug}
D=${DEMO_DIR:-$PWD/target/qt-demo}
WL=${WAYLAND_DISPLAY:?needs a Wayland session}
case $WL in /*) ;; *) WL=$XDG_RUNTIME_DIR/$WL ;; esac
mkdir -p "$D/run" "$D/home" "$D/config/keywarden"
chmod 700 "$D" "$D/run"
export WAYLAND_DISPLAY="$WL" XDG_RUNTIME_DIR="$D/run" HOME="$D/home" XDG_CONFIG_HOME="$D/config"
# no tray icon, keyring or notifications from the demo daemon in the real session
unset DBUS_SESSION_BUS_ADDRESS XDG_DATA_HOME XDG_CACHE_HOME XDG_STATE_HOME KEYWARDEN_PROFILE
printf 'database = "%s"\ntray = false\ncheck_updates = false\nssh_agent = false\n' "$D/demo.kdbx" \
  > "$D/config/keywarden/config.toml"

"$B/keywardend" 2>"$D/daemon.log" &
DPID=$!
trap 'kill $DPID 2>/dev/null || true' EXIT
for i in $(seq 50); do [ -S "$D/run/keywarden/daemon.sock" ] && break; sleep 0.1; done
if [ ! -f "$D/demo.kdbx" ]; then
  echo demo | "$B/kw" new --password-stdin "$D/demo.kdbx" >/dev/null
  awk 'BEGIN { print "name,url,username,password"
    for (i = 0; i < 1500; i++) printf "Site %04d,https://site%d.example.com,user%d@example.com,pw%d\n", i, i, i, i }' \
    > "$D/many.csv"
  "$B/kw" import "$D/many.csv" >/dev/null
else
  echo demo | "$B/kw" unlock --password-stdin >/dev/null
fi
# WALLET=1 opens the wallet window instead: a wallet with the public BIP39 test phrase, balances
# through Tor (needs internet access and cargo build -p keywarden-wallet-core)
if [ -n "${WALLET:-}" ]; then
  if [ ! -f "$D/wallet-seeded" ]; then
    "$B/kw" add --type wallet --title "Demo wallet" \
      --field "Seed=legal winner thank year wave sausage worth useful legal winner thank yellow" >/dev/null
    touch "$D/wallet-seeded"
  fi
  # Tor refuses a state directory with loose permissions (DEMO_DIR may sit on NTFS)
  T=${WALLET_STATE:-$(mktemp -d)}
  mkdir -p "$T/share" "$T/cache"
  chmod 700 "$T" "$T/share" "$T/cache"
  export XDG_DATA_HOME="$T/share" XDG_CACHE_HOME="$T/cache" KEYWARDEN_WALLETD="$B/keywarden-walletd"
  exec target/qt/keywarden-qt --wallet
fi
target/qt/keywarden-qt
