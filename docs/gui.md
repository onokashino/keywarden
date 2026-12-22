# GUI notes: keeping the windows fast

Rules for `keywarden-qt`. Each one comes from a bug that shipped. Read this before adding a
list, an animation or a new screen.

## Rules

### 1. Never build rows the user cannot see

A list that grows with user data (entries, transactions, addresses, codes) is a `ListView` with a
model: rows exist only for the visible part. A `Repeater` over user data builds every row.

- A list inside a page that scrolls as a whole shows the first N rows and a "Show more" row.
- A hard cap such as 200 rows is fine when the rest is reachable through search.

### 2. An animation must end

- No animation that runs for the whole life of a visible element (a progress bar that moves for
  30 seconds, a pulsing badge). Move it in short steps: a timer changes the state once a second
  and a short animation plays the step. See `Pills.qml`.
- A looping animation is only for loading placeholders, and it stops when the data arrives.

### 3. No real work in a binding

A binding runs again whenever anything it reads changes. Sorting, filtering or parsing that
depends on data size belongs in the C++ model or in the service, not in QML.

## Checklist for a new screen or list

1. Can the list grow with user data? Apply rule 1.
2. Does anything animate while the screen just sits there? Apply rule 2.
3. Does a binding compute something that depends on data size? Apply rule 3.
4. Try it with the mouse on a large vault: hover every row and button, scroll to the end, drag
   if it can be dragged.

## How the windows are built

Everything with a window is one program, `keywarden-qt` (`qt/`): C++ with QML on top of the
daemon socket. Its modes: no arguments for the password manager, `--wallet`, `--launcher`,
`--confirm`, `--unlock`.

- Lists are `ListView` with a C++ model (`EntryModel`): rows exist only for the visible part.
  Do not replace it with a `Repeater` over user data.
- Every animation takes its duration from `Theme.fast` or `Theme.smooth`. They are 0 when the
  user turns animations off, and nothing runs forever: appearance is `Entrance.qml`, played once.
- A settings section is a `Card` with `SettingRow` lines and buttons in its footer. No loose
  buttons under the fields.
- Sizes come from `Theme.qml` only: `radiusSmall`/`radius`/`radiusLarge`, `control`/`controlSmall`,
  `inset`, `fontSmall` to `fontDisplay`. No numbers of your own for corners, button heights, text
  sizes or card insets: ten slightly different corner radii is what made the window look uneven.
- The window forbids reading its memory (no core dumps, no `/proc/<pid>/exe`), and the desktop
  portal refuses such a process. System file dialogs therefore go through `FilePicker.qml` and
  `FolderPicker.qml` and are opened with `pick()`, never `open()`: protection is lifted while
  the dialog is on screen and comes back when it closes.
- Everything that reacts to a click shows the pointing hand: a `HoverHandler` with
  `cursorShape: Qt.PointingHandCursor` next to every `TapHandler`, and inside ready-made Qt
  controls (`ComboBox`, `Slider`, menu items). Text fields keep the text cursor.
- The main window is four columns: `Rail.qml` (pages, settings, lock), `TreePanel.qml` (folder
  tree and tags, hidden with Ctrl+B and shown again while an entry is dragged), the list and the
  entry card. Folder, type and tags filter together: the folder is the scope, `vault.kindFilter`
  and `vault.tagFilter` narrow it. A new filter goes into that row above the list, not into the rail.
- The wallet window is `keywarden-qt --wallet` (`WalletMain.qml`, `src/wallet.cpp`). It holds no
  network code: it starts `keywarden-walletd` (crate `keywarden-wallet-core`, module `service`)
  beside itself and talks JSON lines over its stdin and stdout. Amounts in minimal units cross that
  boundary as strings. A new wallet feature is a request or an event in `service.rs` first, then
  a property in `Wallet`, then QML. A command that needs no state of its own in the window
  (signing a message, payment requests, the journal, advice, the guide) skips the property: QML
  calls `wallet.ask(request, callback)`. Operations without a form (replacing a stuck transfer,
  staking, a swap) reuse the send screen through `sending.bare`: progress, PIN or master
  password, the result.
- Where the keys live is chosen when the service starts (`storage` in the wallet config): the
  Keywarden database or the wallet's own storage, which is the same `keywardend` under the
  profile `wallet`. After `set_storage` the window restarts itself with `wallet.restart()` and
  points `vault` at that profile.
- Favourites are the tag named `vault.favoriteTag` (the same tag the Bitwarden import sets). It is
  shown as a star and as its own row in the tree, never among ordinary tags.
- A button without a caption is `IconBtn.qml` with `tip` set; tooltips are `Tip.qml`, never the
  stock `ToolTip`. Countdowns are drawn with `Pills.qml`.
- One focus ring, `FocusRing.qml`, for everything that takes keyboard focus. It shows for keyboard
  focus only. A list shows it on the current row, not around the list.
- A highlighted row inside a card uses `RowFill.qml`: it stays inside the card border and rounds
  only the corners that touch the card's corners.
- Look at a change in real scale at three window widths (900, about 1250, 1600), not on a
  shrunken screenshot: the entry card switches to labels above values when it gets narrow.
- The window asks the daemon instead of copying logic: field labels, templates, autostart, the
  terminal for ssh. If the window needs something the daemon knows, add a request.
- A QML property must not start with `on` (QML reads it as a signal handler), and the window
  needs 8 bits per colour channel (`QSurfaceFormat` in `main.cpp`), or dark themes turn greenish.
- Checks: `make qt` (model tests and translations), `make e2e-qt` (the window's logic against a
  real daemon). To look at a change: `sh qt/demo.sh`.
