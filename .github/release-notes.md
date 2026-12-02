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

## New in 0.5.0

**Keywarden Wallet (preview)**

- The swap screen is one compact form: a large amount, asset buttons that open a list of tokens of this network and coins of other networks, and an arrow that flips the pair. The rate is asked automatically after you edit the form.
- Details in one card: the rate per unit, the least you get, the provider with its fee and time, and the rate tolerance of 0.5%, 1% or 3%.
- Where to receive: any of your own addresses in the destination network, shown in full, with a button for the next address of the same seed, or any other address. For another address Keywarden shows a warning with the full address before signing instead of refusing.

**Browser extension**

- Payment and sign-in forms inside a frame from another address (for example a card form of a payment service) are now filled too. Only after a click in the menu, which names the address of the frame; logins are matched against the frame's own address, and card data is confirmed in Keywarden for that address. Fill on page load, silent 2FA codes, personal details, saving and passkeys stay off in such frames.

## Verify

```sh
sha256sum -c SHA256SUMS --ignore-missing
```

The macOS build is not notarized yet. If you download the archive with a browser instead of the script, run `xattr -dr com.apple.quarantine keywarden-*` before starting it.

Docs: https://onokashino.github.io/keywarden/docs/ · Privacy: https://onokashino.github.io/keywarden/privacy/
