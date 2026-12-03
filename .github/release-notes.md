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

## New in 0.6.1

**Swaps from TRON (Keywarden Wallet)**

- Inside TRON: TRX, USDT, USDC and the TRC-20 tokens you added are swapped through SunSwap. The wallet asks SunSwap V2 and the V3 pools at once and takes the better rate.
- To other networks: TRX and USDT go through THORChain, the same way as from Bitcoin, Ethereum and BNB.
- Before signing, Keywarden reads the transaction itself and shows what you give, the least you get, the receiving address, the contract and the fee limit. A token allowance is given to one SunSwap router and for the exact amount only.
- A swap inside TRON costs about 16 TRX in network fees when you have no staked energy; a token needs a separate allowance transaction first.

**Creating a wallet**

- The wallet no longer asks you to retype three words of the new phrase: the phrase is saved in Keywarden anyway.

## Verify

```sh
sha256sum -c SHA256SUMS --ignore-missing
```

The macOS build is not notarized yet. If you download the archive with a browser instead of the script, run `xattr -dr com.apple.quarantine keywarden-*` before starting it.

Docs: https://onokashino.github.io/keywarden/docs/ · Privacy: https://onokashino.github.io/keywarden/privacy/
