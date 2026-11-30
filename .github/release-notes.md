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

## New in 0.4.0

**Keywarden Wallet (preview)**

- Swap inside a network: Uniswap V2 on Ethereum and PancakeSwap V2 on BNB Chain. The rate comes from the router contract itself, a token approval is given for the exact amount only, and the swap carries a floor 1% below the quote. Keywarden reads the whole call and shows what you give, the least you get and where it arrives; other contract calls stay refused.
- Swap between networks through THORChain from Bitcoin, Litecoin, Dogecoin, Ethereum and BNB Chain to any of the seven networks. The wallet writes the memo itself, Keywarden parses it and shows what comes back and to which of your addresses.
- Solana staking: stake with a validator, stop and withdraw, with a list of validators, their commission and stake. The stake account is derived from your own address, so Keywarden can check it is yours before signing.
- TRON: vote for network representatives and claim the reward.
- Sign a message with a wallet address and verify a signature, in every network.
- Watch-only wallets by account key or addresses, and wallets from a private key of a single address (Ethereum, BNB, TRON, Solana).
- Value in ordinary money (USD, EUR, RUB), an overview of all wallets, search with Ctrl+K, saved payment requests, history export to CSV.
- A journal page (Ctrl+L) with every request the wallet makes and how long it took. Addresses and transaction numbers are shortened, secrets never get there.
- A server picker: public servers that need no key, with response time measured over the same route the wallet uses, fastest first.
- Interface: a new unlock screen, placeholders while the network answers, page transitions, its own app icon.
- Still a preview: none of the new operations has been broadcast with real coins by us yet. Start in Testnet (Ctrl+T) and with small amounts.

**Installer**

- Arrow-key menus, and the optional parts as one checklist shown on a first install.

## Verify

```sh
sha256sum -c SHA256SUMS --ignore-missing
```

The macOS build is not notarized yet. If you download the archive with a browser instead of the script, run `xattr -dr com.apple.quarantine keywarden-*` before starting it.

Docs: https://onokashino.github.io/keywarden/docs/ · Privacy: https://onokashino.github.io/keywarden/privacy/
