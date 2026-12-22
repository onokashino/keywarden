#!/bin/sh
# Qt windows end to end: the window's logic (qt/src/vault.cpp) against a real keywardend with a
# throwaway vault. Run in docker: make e2e-qt
set -eu
export XDG_RUNTIME_DIR=$(mktemp -d) XDG_CONFIG_HOME=$(mktemp -d) XDG_STATE_HOME=$(mktemp -d) HOME=$(mktemp -d)
chmod 700 $XDG_RUNTIME_DIR
B=${CARGO_TARGET_DIR:-target}/debug
Q=${QT_BUILD:-target/qt-docker}
W=$(mktemp -d)
mkdir -p $XDG_CONFIG_HOME/keywarden
printf 'database = "%s"\ntray = false\ncheck_updates = false\nssh_agent = false\n' "$W/db.kdbx" \
  > $XDG_CONFIG_HOME/keywarden/config.toml
# confirmations are answered by a script: it records the question and allows it
export KEYWARDEN_E2E_ASKED=$W/asked
printf 'confirm_command = ["sh", "-c", "echo \\"$1\\" >> %s; exit 10", "confirm"]\n' "$W/asked" \
  >> $XDG_CONFIG_HOME/keywarden/config.toml
mkdir -p $HOME/.ssh && printf 'Host stand\n  HostName 192.0.2.10\n  User root\n' > $HOME/.ssh/config
$B/keywardend 2>$W/daemon.log &
DPID=$!
trap 'kill $DPID 2>/dev/null || true' EXIT
for i in $(seq 50); do [ -S $XDG_RUNTIME_DIR/keywarden/daemon.sock ] && break; sleep 0.1; done
echo t | $B/kw new --password-stdin $W/db.kdbx >/dev/null
$B/kw lock >/dev/null
KEYWARDEN_LANG=ru QT_QPA_PLATFORM=offscreen $Q/vault-e2e
echo; echo "E2E QT OK"
