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

## New in 0.6.6

**Security**

- Wallet: only transfers sent from this wallet can be sped up. A rogue server could show a fake pending transfer to its own address and get the speed-up signed, the attack reported against Electrum. A transfer the wallet did not send can only be cancelled, at the current fee rate.
- Wallet: a recipient that looks like a known address by its first and last characters is flagged in red, and such incoming transfers are marked in the history.
- Review fixes across the daemon, the keyring, sync and signing: the PIN is stored inside the vault, keyring sessions are bound to their client, forwarded SSH agents never get a 15-minute approval, WebDAV refuses redirects and plain HTTP outside the network it was set up in, and more.

**Wallet**

- Approvals tab for Ethereum, BNB and TRON: see which contracts may spend your tokens and revoke them with one click.
- Speed up a stuck incoming Bitcoin or Litecoin transfer (CPFP).
- Watch-only wallets send through a hardware wallet, Sparrow or Electrum: the transfer goes out as a PSBT file, QR code or text and comes back signed.
- A swap that pays noticeably less than the market rate is flagged before you confirm it.

**Password manager**

- Import from 1Password (.1pux) and Proton Pass, export to Bitwarden JSON. Entries already in the vault are skipped on import.
- Merge with a different vault, like Merge from database in KeePassXC.
- Emergency kit: a one-page PDF to print, with where the vault is, whether a key file is needed and boxes for the master password and a seed phrase.
- A warning in the editor when the password is already used in other entries.
- KeePassXC-style keys in the entry list: Ctrl+C, Ctrl+T, Ctrl+Shift+U, Ctrl+A, and Empty trash in the trash menu.
- Messages are read out by screen readers.

**Sync**

- Sync now and Pause buttons, and a log that opens to the entries each merge touched.
- WebDAV servers with their own certificate (a NAS): trust it by its SHA-256 fingerprint.

**SSH**

- Import PuTTY .ppk, PEM and PKCS#8 keys.
- A key can be limited to its own servers: other servers neither see it nor get a signature. Keys meant for the server are offered first.

**Browser extension**

- Equivalent domains: a login for google.com also works on youtube.com, plus your own groups.
- Saves cards and addresses after a checkout.
- Adds 2FA from a QR code on the open page.
- Passkeys appear in the suggestions under the login field.
- The save prompt shows how strong the password is and whether it is reused.
- The generator follows a site's password rules.

**Command line**

- `kw read` and `kw run` put secrets into scripts and environment variables with `kw://entry/field` references.
- `--json` for every list, distinct exit codes, shell completions and man pages (`kw completions`, `kw man`).
- `kw sync now`, `kw sync webdav --cert`.

**Autotype**

- Works on GNOME and KDE under Wayland through the desktop portal: pick the entry in the launcher.

## Verify

```sh
sha256sum -c SHA256SUMS --ignore-missing
```

Docs: https://onokashino.github.io/keywarden/docs/ · Privacy: https://onokashino.github.io/keywarden/privacy/
