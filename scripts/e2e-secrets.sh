#!/bin/sh
# Secret Service: настоящий secret-tool (libsecret, сессия dh-ietf1024) против keywardend
# на отдельной сессионной шине. Запуск в docker: make e2e-secrets
set -eu
if [ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ]; then
  exec dbus-run-session -- sh "$0" "$@"
fi
export XDG_RUNTIME_DIR=$(mktemp -d) XDG_CONFIG_HOME=$(mktemp -d) XDG_STATE_HOME=$(mktemp -d) HOME=$(mktemp -d)
chmod 700 $XDG_RUNTIME_DIR
B=${CARGO_TARGET_DIR:-target}/debug
W=$(mktemp -d)
printf 't\nt\n' | keepassxc-cli import -q -p -t 100 crates/keywarden-core/tests/fixtures/kpxc-full.xml $W/db.kdbx >/dev/null
mkdir -p $XDG_CONFIG_HOME/keywarden
cat > $XDG_CONFIG_HOME/keywarden/config.toml <<CFG
database = "$W/db.kdbx"
secret_service = true
confirm_command = ["sh", "-c", "echo \$1 >> $W/asked; exit 11", "confirm"]
CFG
$B/keywardend 2>$W/daemon.log &
DPID=$!
trap 'kill $DPID 2>/dev/null || true' EXIT
for i in $(seq 50); do [ -S $XDG_RUNTIME_DIR/keywarden/daemon.sock ] && break; sleep 0.1; done
step() { printf '\n== %s\n' "$*"; }
echo t | $B/kw unlock --password-stdin
for i in $(seq 50); do grep -q "обслуживает org.freedesktop.secrets" $W/daemon.log && break; sleep 0.1; done
grep "Secret Service" $W/daemon.log

step "store"
printf 'ghp_secret_token' | secret-tool store --label="GitHub token" service git user octo
step "lookup"
test "$(secret-tool lookup service git user octo)" = "ghp_secret_token"
echo "ok: lookup вернул секрет"
step "окно подтверждения спрошено один раз"
test "$(wc -l < $W/asked)" = 1
secret-tool lookup service git user octo >/dev/null
test "$(wc -l < $W/asked)" = 1 && echo "ok: «всегда» запомнено до блокировки"
step "в окне видна команда и тот, кто её запустил"
grep -q 'Команда: secret-tool lookup service git user octo' $W/asked
grep -q "Запущена из: .*e2e-secrets.sh" $W/asked
step "«всегда» привязано к скрипту, который запустил secret-tool"
printf 'secret-tool lookup service git user octo\ntrue\n' > $W/a.sh
cp $W/a.sh $W/b.sh
asked() { wc -l < $W/asked; }
n=$(asked)
sh $W/a.sh >/dev/null
sh $W/a.sh >/dev/null
test "$(asked)" = $((n + 1))
sh $W/b.sh >/dev/null
test "$(asked)" = $((n + 2)) && echo "ok: другой скрипт спрошен заново"
step "без файла скрипта «всегда» не предлагается"
sh -c 'secret-tool lookup service git user octo; true' >/dev/null
tail -n 1 $W/asked | grep -q '"allow_always":false'
step "запись с keywarden:confirm = each спрашивается при каждом чтении"
printf 'reveal-key' | secret-tool store --label="each" app each-test keywarden:confirm each
n=$(asked)
test "$(secret-tool lookup app each-test)" = "reveal-key"
secret-tool lookup app each-test >/dev/null
test "$(asked)" = $((n + 2))
tail -n 1 $W/asked | grep -q '"allow_always":false'
step "причина из KEYWARDEN_REASON попадает в окно"
KEYWARDEN_REASON="сверить адрес" secret-tool lookup app each-test >/dev/null
tail -n 1 $W/asked | grep -q '"reason":"сверить адрес"'
secret-tool clear app each-test
step "справка и второй экземпляр не мешают работающей службе"
$B/keywardend --help | grep -q -- --profile
$B/keywardend --version | grep -q '^keywardend [0-9]'
code=0; $B/keywardend --nope 2>/dev/null || code=$?
test $code = 2
code=0; timeout 10 $B/keywardend 2>$W/second.log || code=$?
test $code = 1
grep -q "служба уже запущена" $W/second.log
test "$(secret-tool lookup service git user octo)" = "ghp_secret_token"
echo "ok: служба отвечает"
step "replace: тот же набор атрибутов перезаписывается"
printf 'new_token' | secret-tool store --label="GitHub token" service git user octo
test "$(secret-tool lookup service git user octo)" = "new_token"
step "search"
secret-tool search --all service git 2>$W/search.err | grep -q "secret = new_token"
! grep -q "expected" $W/search.err
step "запись видна в KeePassXC в папке Secret Service"
echo t | keepassxc-cli show -q -s -a Password $W/db.kdbx "/Secret Service/GitHub token" | grep -x new_token
echo t | keepassxc-cli show -q -a service $W/db.kdbx "/Secret Service/GitHub token" | grep -x git
step "записи вне папки приложениям не видны"
! secret-tool search --all Title GitHub 2>/dev/null | grep -q octo
step "clear"
secret-tool clear service git user octo
! secret-tool lookup service git user octo
step "в логе демона нет секретов"
! grep -E "ghp_secret_token|new_token" $W/daemon.log

step "перенос из чужой связки ключей"
kill $DPID; wait $DPID 2>/dev/null || true
# «старая связка»: второй экземпляр со своей базой держит имя на шине
OLD_RT=$(mktemp -d); chmod 700 $OLD_RT; OLD_CFG=$(mktemp -d); mkdir -p $OLD_CFG/keywarden
printf 'o\no\n' | keepassxc-cli db-create -q -p $W/old.kdbx >/dev/null 2>&1 || cp $W/db.kdbx $W/old.kdbx
cat > $OLD_CFG/keywarden/config.toml <<CFG
database = "$W/old.kdbx"
secret_service = true
secret_service_confirm = false
confirm_command = ["sh", "-c", "echo \$1 >> $W/asked-old; exit 10", "confirm"]
CFG
XDG_RUNTIME_DIR=$OLD_RT XDG_CONFIG_HOME=$OLD_CFG $B/keywardend 2>$W/old.log &
OPID=$!
trap 'kill $DPID $OPID 2>/dev/null || true' EXIT
for i in $(seq 50); do [ -S $OLD_RT/keywarden/daemon.sock ] && break; sleep 0.1; done
(echo o | XDG_RUNTIME_DIR=$OLD_RT XDG_CONFIG_HOME=$OLD_CFG $B/kw unlock --password-stdin) || (echo t | XDG_RUNTIME_DIR=$OLD_RT XDG_CONFIG_HOME=$OLD_CFG $B/kw unlock --password-stdin)
for i in $(seq 50); do grep -q "обслуживает" $W/old.log && break; sleep 0.1; done
printf 'wifi-pass' | secret-tool store --label="Домашний Wi-Fi" setting-name 802-11-wireless-security setting-key psk
printf 'docker-token' | secret-tool store --label="docker" server registry.example.com
# подтверждения выключены, но помеченная запись всё равно спрашивается
test "$(secret-tool lookup server registry.example.com)" = "docker-token"
test ! -e $W/asked-old
printf 'k' | secret-tool store --label="each" app each-test keywarden:confirm each
secret-tool lookup app each-test >/dev/null
test "$(wc -l < $W/asked-old)" = 1 && echo "ok: помеченная запись спрошена при выключенных подтверждениях"
secret-tool clear app each-test
# основной Keywarden без своего Secret Service переносит из старой связки
sed -i 's/^secret_service = true/secret_service = false/' $XDG_CONFIG_HOME/keywarden/config.toml
$B/keywardend 2>>$W/daemon.log &
DPID=$!
trap 'kill $DPID $OPID 2>/dev/null || true' EXIT
for i in $(seq 50); do [ -S $XDG_RUNTIME_DIR/keywarden/daemon.sock ] && break; sleep 0.1; done
echo t | $B/kw unlock --password-stdin
$B/kw secrets-import | tee $W/migrated.txt
grep -q "Перенесено секретов: 2" $W/migrated.txt
$B/kw lock
echo t | keepassxc-cli show -q -s -a Password $W/db.kdbx "/Secret Service/Домашний Wi-Fi" | grep -x wifi-pass
echo t | keepassxc-cli show -q -a setting-key $W/db.kdbx "/Secret Service/Домашний Wi-Fi" | grep -x psk

step "закрытая база: 20 запросов разом открывают одно окно разблокировки"
kill $DPID $OPID 2>/dev/null || true; wait $DPID $OPID 2>/dev/null || true
# окно разблокировки подменено: записывает, что его открыли, и закрывается само через 3 секунды
F=$(mktemp -d); cp $B/keywardend $B/kw $F/
printf '#!/bin/sh\necho "$*" >> %s/unlock-windows\nsleep 3\n' "$W" > $F/keywarden-qt; chmod +x $F/keywarden-qt
sed -i 's/^secret_service = false/secret_service = true/' $XDG_CONFIG_HOME/keywarden/config.toml
$F/keywardend 2>>$W/daemon.log &
DPID=$!
trap 'kill $DPID 2>/dev/null || true' EXIT
for i in $(seq 50); do [ -S $XDG_RUNTIME_DIR/keywarden/daemon.sock ] && break; sleep 0.1; done
for i in $(seq 50); do [ "$(grep -c "обслуживает org.freedesktop.secrets" $W/daemon.log)" -ge 2 ] && break; sleep 0.1; done
for i in $(seq 20); do secret-tool lookup server registry.example.com >/dev/null 2>&1 & done
sleep 1
$F/kw status >/dev/null
wait $(jobs -p | grep -v "^$DPID$") 2>/dev/null || true
test "$(wc -l < $W/unlock-windows)" = 1 && echo "ok: окно одно на 20 запросов"
step "окно закрыли без пароля: следующий запрос не открывает новое"
! secret-tool lookup server registry.example.com >/dev/null 2>&1
test "$(wc -l < $W/unlock-windows)" = 1 && echo "ok: пауза после отказа"
step "одинаковые запросы подтверждаются одним окном"
echo t | $F/kw unlock --password-stdin >/dev/null
printf 'k' | secret-tool store --label="each" app each-test keywarden:confirm each
n=$(asked)
for i in $(seq 10); do secret-tool lookup app each-test >/dev/null 2>&1 & done
wait $(jobs -p | grep -v "^$DPID$") 2>/dev/null || true
test "$(asked)" = $((n + 1)) && echo "ok: десять одинаковых запросов, один вопрос"
echo; echo "E2E SECRETS OK"
