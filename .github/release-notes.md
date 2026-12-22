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

## New in 0.6.3

**Browser extension**

- A generated password is offered for saving as soon as it is put into the field. Before, the save window could still show the password the site had just rejected, and saving it stored the wrong one.
- The save offer survives a move to another subdomain of the same site after sign-up.
- An entry saved on `www.example.com` is now offered on the other subdomains of that site, for example `login.example.com`.

## Verify

```sh
sha256sum -c SHA256SUMS --ignore-missing
```

Docs: https://onokashino.github.io/keywarden/docs/ · Privacy: https://onokashino.github.io/keywarden/privacy/
