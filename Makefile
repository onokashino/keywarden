# Everything runs in Docker with an 8 GB memory limit and no swap.
# cargo and npm caches live in ~/.cache/keywarden-docker so nothing is downloaded twice.

IMAGE   := keywarden-dev
MEM     := 8g
CACHE   := $(HOME)/.cache/keywarden-docker
# label of check containers: docker ps --filter label=$(LABEL)
LABEL  ?= keywarden-dev=1
DOCKER  = docker run --rm --label $(LABEL) --memory $(MEM) --memory-swap $(MEM) \
          --user "$$(id -u):$$(id -g)" -v "$(CURDIR)":/app -w /app \
          -v $(CACHE)/cargo:/cargo -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/app/target \
          -e KEYWARDEN_LANG=ru
CARGO   = $(DOCKER) --name keywarden-$@ -e PATH=/opt/cargo/bin:/usr/bin $(IMAGE) cargo
NODE    = $(DOCKER) --name keywarden-$@ -v $(CACHE)/npm:/npm -e npm_config_cache=/npm -e HOME=/tmp -w /app/extension node:24

.PHONY: image check test clippy build qt e2e-qt wasm ext ext-firefox clean e2e e2e-remote e2e-crash e2e-ext e2e-ssh e2e-secrets check-cross e2e-wine i18n-new i18n-status

# translation: scaffold a new language (make i18n-new CODE=de NAME=Deutsch) and show progress
i18n-new:
	$(DOCKER) --name keywarden-$@ $(IMAGE) sh scripts/i18n-new.sh "$(CODE)" "$(NAME)"
i18n-status:
	docker run --rm --label $(LABEL) --memory 512m --memory-swap 512m --name keywarden-$@ \
	  --user "$$(id -u):$$(id -g)" -v "$(CURDIR)":/app -w /app python:3.13-slim python scripts/i18n-status.py

image:
	mkdir -p $(CACHE)/cargo $(CACHE)/npm
	docker build -t $(IMAGE) -f docker/Dockerfile.dev docker

check: ; $(CARGO) check --workspace --all-targets
test:  ; $(CARGO) test --workspace
clippy:; $(CARGO) clippy --workspace --all-targets -- -D warnings
build: ; $(CARGO) build --workspace --release

# Qt windows (qt/): release build and tests; 4 jobs keep the QML compiler inside the memory limit
qt:
	$(DOCKER) --name keywarden-$@ $(IMAGE) sh -c '\
	  cmake -S qt -B target/qt-docker -G Ninja -DCMAKE_BUILD_TYPE=Release && \
	  cmake --build target/qt-docker -j4 && ctest --test-dir target/qt-docker --output-on-failure'

# Qt windows against a real daemon with a throwaway vault
e2e-qt: qt
	$(CARGO) build -p keywarden-daemon -p keywarden-cli
	$(DOCKER) --name keywarden-e2e-qt $(IMAGE) sh scripts/e2e-qt.sh


# Rust -> WASM -> extension/wasm (imported by background.ts)
wasm:
	$(DOCKER) --name keywarden-wasm -e PATH=/opt/cargo/bin:/usr/bin $(IMAGE) sh scripts/build-wasm.sh

ext: wasm
	$(NODE) sh -c "npm install && npm run build"
ext-firefox: wasm
	$(NODE) sh -c "npm install && npm run build:firefox"

clean:
	rm -rf target extension/.output extension/.wxt extension/wasm

# daemon + kw on a KeePassXC database, result checked with keepassxc-cli
e2e:
	$(CARGO) build -p keywarden-daemon -p keywarden-cli
	$(DOCKER) --name keywarden-e2e $(IMAGE) sh scripts/e2e-cli.sh

# WebDAV (Apache mod_dav) и обмен в сети: два демона в одной docker-сети
e2e-remote:
	$(CARGO) build -p keywarden-daemon -p keywarden-cli
	sh scripts/e2e-remote-run.sh $(IMAGE) 2g $(LABEL) $(CACHE)
	DAV_KIND=nextcloud sh scripts/e2e-remote-run.sh $(IMAGE) 2g $(LABEL) $(CACHE)
	SPLIT=1 sh scripts/e2e-remote-run.sh $(IMAGE) 2g $(LABEL) $(CACHE)

e2e-crash:
	$(CARGO) build -p keywarden-daemon -p keywarden-cli
	$(DOCKER) --name keywarden-e2e-crash $(IMAGE) sh scripts/e2e-crash-clipboard.sh

# Windows and macOS from Linux: clippy without linking (the windows are Qt and are built for Linux only)
check-cross:
	$(DOCKER) --name keywarden-$@ -e HOME=/tmp -e CC_aarch64_apple_darwin=zigcc-macos \
	  -e PATH=/opt/cargo/bin:/usr/bin:/usr/local/bin $(IMAGE) sh -c '\
	  for t in x86_64-pc-windows-gnu aarch64-apple-darwin; do \
	    cargo clippy -q --target $$t -p keywarden-core -p keywarden-daemon -p keywarden-cli \
	      -p keywarden-host --all-targets -- -D warnings || exit 1; done; \
	  cargo clippy -q --target x86_64-pc-windows-gnu -p keywarden-wallet-core --all-targets -- -D warnings'

# daemon and kw for Windows under Wine: named pipe, unlock, write, lock
e2e-wine:
	$(CARGO) build -q --release --target x86_64-pc-windows-gnu -p keywarden-daemon -p keywarden-cli
	docker build -q -t keywarden-wine -f docker/Dockerfile.wine docker
	mkdir -p target/wine && rm -f target/wine/test.kdbx
	$(DOCKER) --name keywarden-$@-db $(IMAGE) sh -c "printf 'pw\\npw\\n' | keepassxc-cli db-create -p target/wine/test.kdbx >/dev/null && printf 'pw\\n' | keepassxc-cli add -u octo target/wine/test.kdbx GitHub -g >/dev/null"
	$(DOCKER) --name keywarden-$@ keywarden-wine sh scripts/e2e-wine.sh

e2e-ext: ext
	$(CARGO) build -p keywarden-daemon -p keywarden-cli -p keywarden-host
	$(DOCKER) --name keywarden-e2e-ext -v $(CACHE)/npm:/npm -e npm_config_cache=/npm $(IMAGE) sh scripts/e2e-ext.sh

e2e-ssh:
	$(CARGO) build -p keywarden-daemon -p keywarden-cli
	# ssh-keygen and ssh-add need the uid in /etc/passwd; sshd in the test also needs an existing
	# shell, which the host user may lack in the image: a copy with /bin/sh
	awk -F: -v OFS=: -v u=$$(id -u) '$$3 == u { $$7 = "/bin/sh" } 1' /etc/passwd > $(CACHE)/passwd-sh
	$(DOCKER) --name keywarden-e2e-ssh -v $(CACHE)/passwd-sh:/etc/passwd:ro -v /etc/group:/etc/group:ro $(IMAGE) sh scripts/e2e-ssh.sh

e2e-secrets:
	$(CARGO) build -p keywarden-daemon -p keywarden-cli
	$(DOCKER) --name keywarden-e2e-secrets -v /etc/passwd:/etc/passwd:ro -v /etc/group:/etc/group:ro $(IMAGE) sh scripts/e2e-secrets.sh
