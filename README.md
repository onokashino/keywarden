<p align="center"><img src="site/assets/logo.svg" width="96" height="96" alt=""></p>

<h1 align="center">Keywarden</h1>

**English** · [Русский](README.ru.md) · [Website & docs](https://onokashino.github.io/keywarden/)

A fast, keyboard-first password manager built on the KeePass format (KDBX 4) for Linux.
Your database stays a plain `.kdbx` file: KeePassXC, KeePassDX and
KeePassium open it without conversion, and any file sync (Syncthing, Nextcloud, Dropbox)
keeps your devices in step.

![Keywarden main window](site/assets/shots/main.webp)

## Highlights

- **Launcher**: a hotkey opens a search box over any window, Enter copies the password,
  Ctrl+U the username, Ctrl+T the 2FA code. The clipboard is marked secret and cleared after 30 s.
- **Real KeePass compatibility**: every save is written, decrypted back and compared before
  it replaces the file; a backup is kept for each write; external edits are merged, not overwritten.
- **Browser extension** for Firefox and Chromium: autofill, 2FA, saving new passwords, passkeys
  stored in the KeePassXC format. Every new site is confirmed in a Keywarden window.
- **Entry types**: login, card, identity, note, SSH key, passkey, crypto wallet.
- **2FA codes** like an authenticator app, with QR import and `.2fas` import and export.
- **SSH agent** with per-use confirmation, `kw ssh`, a terminal server picker by vault folder, and `kw ssh add` to add a server step by step; **autotype**, **password health** (weak, reused,
  Have I Been Pwned with k-anonymity), Secret Service replacement on Linux.
- **Wallet** (preview, its own window: `keywarden-qt --wallet`): Bitcoin, Litecoin, Dogecoin, Ethereum,
  BNB, Solana and TRON with their tokens, over a built-in Tor and open servers that need no key.
  Seed phrases and keys stay in the vault: every transfer is parsed, shown and signed by Keywarden
  itself after your PIN or master password. History in every network, coin control, fee bumping,
  a graph of which of your addresses are already linked.
- **Hardened by default**: secrets are zeroized, the process refuses core dumps and debuggers,
  local sockets accept only your own user.

## Install

One command, no root or administrator rights:

| System | Command |
| --- | --- |
| Linux x86_64 | `curl -fsSL https://onokashino.github.io/keywarden/install.sh \| sh` |

The script downloads the latest release, checks it against `SHA256SUMS` and installs it. Run it
again later to update, to fix a broken installation, or to choose the optional parts (browser
link, SSH agent for all programs). The archives themselves are on the
[Releases](https://github.com/onokashino/keywarden/releases) page.

Then install the [Firefox extension](https://addons.mozilla.org/firefox/addon/keywarden/) and connect it with `kw browser-setup`. Full guide:
[onokashino.github.io/keywarden/docs](https://onokashino.github.io/keywarden/docs/).

## Building from source

Rust 1.92+ for the service, `kw` and the wallet service; Qt 6.8+ with CMake for the windows
(`keywarden-qt`, folder `qt/`).

```sh
cargo build --release -p keywarden-daemon -p keywarden-cli -p keywarden-host -p keywarden-wallet-core
cmake -S qt -B target/qt-docker -G Ninja -DCMAKE_BUILD_TYPE=Release && cmake --build target/qt-docker
sh scripts/install.sh
```

A release archive is built in Docker, with Qt inside: `docker/Dockerfile.release` and
`scripts/release-linux.sh`.

The project's own checks run in Docker; see [CONTRIBUTING.md](CONTRIBUTING.md).

## Translations

Keywarden speaks English and Russian, and any language can be added without touching the code:
see [docs/translating.md](docs/translating.md).

## Security

Please report vulnerabilities privately, see [SECURITY.md](SECURITY.md).

## License

[GPL-3.0-or-later](LICENSE).
