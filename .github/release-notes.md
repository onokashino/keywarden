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

## New in 0.3.0

**Keywarden Wallet (preview).** A separate app, `keywarden-wallet`, installed together with Keywarden: Bitcoin, Litecoin, Dogecoin, Ethereum, BNB Chain, Solana and TRON with their tokens.

- Seed phrases and keys stay in the vault. The wallet prepares a transfer; Keywarden parses it itself, shows the recipient, the amount and the fee in its own window, asks for your PIN or master password and signs. What it cannot fully parse, it refuses.
- Everything goes through a built-in Tor and open servers that need no key or account. Every server can be replaced, explorer servers can be turned off.
- History in every network, tokens by contract address, coin control and freezing, several recipients, your own fee, speeding up and cancelling a stuck transfer, a graph of which of your addresses are already linked, TRON resources and staking, Solana tokens and priority fee.
- This is a preview: not every kind of transfer has been run with real coins yet. Start in Testnet (Ctrl+T) and with small amounts. Docs: https://onokashino.github.io/keywarden/docs/#wallet

**Keywarden**

- Fixed: after moving or deleting an entry that had been edited, every later save failed with "saved copy does not match" until the vault was locked and unlocked.
- Fixed: clicking another entry while editing left the editor bound to the old entry, so the edit went into it. An editor without changes now closes; unsaved changes block the switch.
- The generator keeps copied passwords in a history inside the vault, so a generated password you forgot to save is not lost.
- 2FA can be moved from one entry to another or detached into its own entry.
- `kw ssh add` adds an SSH server step by step or in one line, with its key, jump host and folder.

## Verify

```sh
sha256sum -c SHA256SUMS --ignore-missing
```

The macOS build is not notarized yet. If you download the archive with a browser instead of the script, run `xattr -dr com.apple.quarantine keywarden-*` before starting it.

Docs: https://onokashino.github.io/keywarden/docs/ · Privacy: https://onokashino.github.io/keywarden/privacy/
