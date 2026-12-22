# Windows the daemon opens by itself

`keywardend` opens two kinds of windows without being asked by the person at the keyboard: the
unlock window (a program needs the vault and it is locked) and the confirmation window (a
program asks for a secret, a signature, a pairing). Programs ask whenever they like, also when
nobody is at the computer. Without rules the windows pile up: one per request, hundreds after a
lunch break. The rules live in `crates/keywarden-daemon/src/gate.rs`.

## Unlock window

- At most one unlock window exists at any time, whoever asks: the keyring (Secret Service), the
  SSH agent or the browser extension.
- A request that arrives while the window is open joins the wait. It does not open a window.
- The window lists who is waiting (`unlock_waiters` request), so the person sees what the
  password is for before typing it.
- Every waiting request has its own patience (20 seconds for the keyring, 2 minutes for SSH).
  When it runs out the request fails with "locked", the window stays.
- The window closed without unlocking, or left alone for 10 minutes, means "not now": for the
  next 60 seconds requests fail at once and no window opens.

## Confirmation window

- Confirmations are shown one at a time, in the order they came.
- Requests with the same text from the same program are one question: one answer goes to all
  of them. This is only for reading secrets and SSH keys. Signing a transaction or a message is
  never merged: every signature is asked separately.
- The window says how many more requests wait behind it and has "Deny all" for the whole queue.
  There is no "Allow all": a queue can hold requests the person has not seen.
- No answer for 60 seconds means nobody is there. The request is denied and so is everything
  that waits behind it, instead of showing the queue to an empty chair for hours.

## Entries that are confirmed on every read

An entry with the field `keywarden:confirm = each` is never handed out without a window:

- through the keyring (Secret Service): no "Allow always", asked even when confirmations are off;
- through the daemon socket (`kw show -s`, `kw copy`, the windows, the local API): revealing its
  secrets, copying a field, reading an attachment or the 2FA link asks first. Without this the
  mark would only guard the keyring, and any program of the same user could read the entry
  with `kw`.

Not covered: the 2FA code itself (the window refreshes it every 30 seconds), exports of the whole
vault, auto-type and the browser extension.

## Access journal

Every request for a secret through the keyring or for a marked entry through the socket is
recorded: time, program, entry titles, outcome. No secret values. The journal lives in memory
(200 records) and is shown in Settings together with the programs that hold "Allow always",
which can be revoked there.

## What this does not do

- It does not decide for the person. Nothing is allowed without a click.
- It does not remember a denial: the next request from the same program asks again (after the
  pause, for the unlock window).
