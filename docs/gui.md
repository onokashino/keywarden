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
