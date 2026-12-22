Keywarden is a local password manager for KeePass (KDBX 4) databases with a desktop app, a CLI, a browser extension, an SSH agent and TOTP codes. Nothing leaves your computer.

## Install

**Linux (x86_64)**

```sh
curl -fsSL https://onokashino.github.io/keywarden/install.sh | sh
```

The script downloads the archive, checks it against `SHA256SUMS` and installs into `~/.local/bin` without root, with a systemd user service and a menu entry. Read the script first if you like: https://onokashino.github.io/keywarden/install.sh

**Later**

Run the same command again. It checks the installation, offers to fix what is broken, updates to the latest release, and lets you choose the optional parts (browser link, SSH agent for all programs). The installer speaks English and Russian.

**Browser extension**

Firefox: https://addons.mozilla.org/firefox/addon/keywarden/. The extension talks only to the Keywarden app on the same computer.

## New in 0.6.5

**New windows**

- Every window is rebuilt on Qt as one program, `keywarden-qt`: the password manager, the launcher, the confirmation and unlock windows and the wallet. Lists stay smooth on large vaults, and the look is new throughout.
- The main window has a folder tree next to the list, filters by type and tag, drag and drop, a codes page and a password health page.
- The installer removes the old `keywarden-ui` and `keywarden-wallet` programs. Qt comes inside the archive, nothing has to be installed in the system.

**Wallet (preview)**

- New wallet window. Sending in every network, several addresses and key paths, contacts, staking (Solana, TRON), payment requests, message signing, a links graph and a journal.
- Swaps with a choice of route: Uniswap V2 and V3, PancakeSwap V2 and V3, SunSwap, and THORChain between networks.
- The wallet can keep its keys in its own storage with a separate master password instead of the Keywarden vault.

**Browser extension**

- Edit entries and create logins, cards, identities and notes from the extension window, with a folder and tags.
- The entry card shows every field. A hidden field is shown only after you confirm it in the Keywarden window.
- The window opens at once with the last list, follows an unlock by itself and can be driven from the keyboard.
- A list of sites where the extension stays out of the way.
- Field icons no longer run on timers, and pages are scanned again only when their fields change.

**Security**

- Programs that ask the keyring (Secret Service) for a secret are named in a confirmation window.

**Windows and macOS**

- This release is for Linux only. Builds for Windows and macOS will return when the new windows are built for them.

## Verify

```sh
sha256sum -c SHA256SUMS --ignore-missing
```

Docs: https://onokashino.github.io/keywarden/docs/ · Privacy: https://onokashino.github.io/keywarden/privacy/
