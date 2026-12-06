Keywarden is a local password manager for KeePass (KDBX 4) databases with a desktop app, a CLI, a browser extension, an SSH agent and TOTP codes. Nothing leaves your computer.

## Install

**Linux (x86_64) and macOS (Apple Silicon)**

```sh
curl -fsSL https://onokashino.github.io/keywarden/install.sh | sh
```

The script downloads the archive for your system, checks it against `SHA256SUMS` and installs into `~/.local/bin` without root. On Linux it also adds a systemd user service and a menu entry. Read the script first if you like: https://onokashino.github.io/keywarden/install.sh

**Windows (x86_64)**

```powershell
irm https://onokashino.github.io/keywarden/install.ps1 | iex
```

Installs into `%LOCALAPPDATA%\Programs\Keywarden` without administrator rights, adds `kw` to PATH, a Start menu shortcut and the browser link.

**Later, on any system**

Run the same command again. It checks the installation, offers to fix what is broken, updates to the latest release, and lets you choose the optional parts (browser link, SSH agent for all programs). The installer speaks English and Russian.

**Browser extension**

Firefox: https://addons.mozilla.org/firefox/addon/keywarden/. The extension talks only to the Keywarden app on the same computer.

## New in 0.6.2

**Faster interface**

- The entry list stays smooth with large vaults: it now draws only the rows on screen, so hovering and scrolling a vault with thousands of entries no longer drops frames.
- The app no longer keeps a processor core busy while an entry with a 2FA code is open or while a "copied" notice is shown.
- Keywarden Wallet: the history, address and links tabs open and scroll faster. Long histories show 100 operations at a time with a "Show more" row.

**Addresses and tokens (Keywarden Wallet)**

- Every address in the address list shows its derivation path, so you can find the same address in another wallet.
- Tokens are counted across all addresses of the wallet: the tokens tab shows the total and how much sits on each address, and the address list shows the tokens next to each address.
- The wallet's unlock screen looks the same as in the main app.

## Verify

```sh
sha256sum -c SHA256SUMS --ignore-missing
```

The macOS build is not notarized yet. If you download the archive with a browser instead of the script, run `xattr -dr com.apple.quarantine keywarden-*` before starting it.

Docs: https://onokashino.github.io/keywarden/docs/ · Privacy: https://onokashino.github.io/keywarden/privacy/
