# GUI notes: keeping the GPUI apps fast

Rules for `keywarden-ui` and `keywarden-wallet`, written after a round of lag hunting. Every
rule below comes from a bug that shipped. Read this before adding a list, an animation or a
new screen.

## How GPUI redraws

- There is no view caching in these apps. Any `cx.notify()`, hover change, scroll step or
  animation frame runs the whole window's `render` again, then layout and paint for the
  whole tree.
- So the cost of one frame is the cost of everything on screen, and a hover over one row pays
  for all rows.
- An animation asks for a new frame on every display refresh while it runs. On a 165 Hz
  monitor a frame has 6 ms. One element that animates forever redraws the whole window
  forever.

## Rules

### 1. Never build rows the user cannot see

A list that grows with user data (entries, transactions, addresses, codes) must not build
every row on every frame.

- Scrolling list with rows of one height: draw the visible range plus a few spare rows, and
  put empty spacers above and below. See `visible_rows` and `render_list` in
  `crates/keywarden-ui/src/main_window.rs`.
- List inside a page that scrolls as a whole: show the first N rows and a "Show more" row.
  See `rows_shown` and `more_row` in `crates/keywarden-wallet/src/histui.rs`.
- A hard cap such as `.take(200)` is fine when the rest is reachable through search.

What went wrong: the entry list built up to 500 rows per frame. One frame took about 20 ms,
so every hover step dropped frames.

### 2. An animation must end

- No animation that runs for the whole life of a visible element (a progress bar that moves
  for 30 seconds, a pulsing badge). Move it in short steps instead: a timer changes the state
  once a second and a 200 ms animation plays the step. See `countdown_bar`.
- `.repeat()` is only for loading indicators, and the element must leave the tree when the
  load ends or fails.

What went wrong: the 2FA countdown bar animated continuously and kept one core busy while
an entry with a code was open.

### 3. An animation id must stay the same between frames

The id decides whether an animation continues or starts again. Build it from state that
changes only when the animation should replay: a counter, an entry id, a generation number.

- Never from `elapsed()`, `Instant::now()`, a frame counter or anything else that differs on
  the next frame. Such an animation restarts on every frame and never finishes.

What went wrong: the toast id used `status_at.elapsed().as_nanos()`. The toast replayed its
entrance on every frame for the 5 seconds it was shown.

### 4. No real work inside `render`

`render` runs on every frame, so it only reads state and builds elements.

- Do not clone large vectors there. Borrow them.
- Do not sort, group, derive keys or addresses, parse or build graphs there. Do it once when
  the data arrives and keep the result next to the data. See `Network::links`, filled where
  the history is stored.
- Nothing that touches the network, the disk or the daemon.

What went wrong: `history::links` and a full copy of the history ran on every frame of the
address and links tabs.

## Measuring

Debug builds time the top-level `render` of both apps (`keywarden_kit::FrameTimer`).

- `KEYWARDEN_SLOW_FRAME_MS=30` (the default) logs only slow frames.
- `KEYWARDEN_SLOW_FRAME_MS=0` logs every frame. Count the lines to see how many frames a
  scenario produced and take the worst one.

What to look at:

| Check | Healthy | Meaning when it is not |
|---|---|---|
| Frames while nothing happens | 0, or a few per second for a text cursor | Something animates without end (rules 2 and 3) |
| `render` time | under 1 ms in a debug build | Too many elements or work inside `render` (rules 1 and 4) |
| CPU time per hover sweep | tens of ms per second | Each frame is heavy: layout and paint of a big tree (rule 1) |
| Memory after hundreds of clicks | unchanged | Observers or tasks pile up |

Test with real sizes: a vault with 1500 entries, 60 entries with 2FA codes, a wallet with a
long history. Small demo data hides every problem above.

## Checklist for a new screen or list

1. How many rows can it have with a large vault or a busy wallet? If it is not bounded, apply
   rule 1.
2. Does anything animate longer than about half a second? Apply rule 2.
3. Is every animation id built from stable state? Apply rule 3.
4. Does `render` clone, sort or compute something that depends on data size? Apply rule 4.
5. Measure it: idle frames must be zero and `render` under 1 ms.
6. Try it with the mouse: hover every row and button, scroll to the end, drag if it can be
   dragged.

## Known weak spots

- The 2FA codes page builds a card for every code. Fine for tens of codes, not measured for
  hundreds.
- While an entry is dragged the entry list builds all rows again, because the opening gap
  changes the list height. Measured with 500 rows: about 1.5 ms per frame, 5 ms at worst.
- The first 14 rows of the entry list replay their entrance when they scroll back into view.
- Token balances in the wallet's address list are loaded when the tab opens and are dropped
  on a balance refresh until the tab is opened again.

## Qt windows (`qt/`)

The new windows are C++ with QML on top of the daemon socket. The rules above still apply; what
is specific to them:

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
