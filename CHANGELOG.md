# Changelog

## Unreleased

- Reading a delayed clipboard format no longer changes the clipboard sequence
  number, as on a normal desktop.

## 0.1.1

- MinHook is gone. Sidestage patches functions with its own small Rust module and
  no longer contains C code.
- Apps can copy the screen: they get a picture of their own agent's windows.
- Releasing Alt after an Alt shortcut no longer opens the menu bar, as on a
  normal desktop.
- Closing a desktop also ends apps that started outside Sidestage's group. An app
  with a window on the visible desktop is never touched.

## 0.1.0

First public version.
