# Contributing

`crates/core` holds shared state, input and loading the DLL. `crates/shim` is the
DLL. `crates/cli` is the command, the host and the MCP server.

## Tests

They need Python 3.12, Chrome or Edge, and a signed-in Windows session. They run
on hidden desktops and take about two minutes:

```
cargo build --release
python tests/run.py
```

`--long` runs the same tests for longer. Each file in `tests` also runs alone.

Two scripts type and click on your **visible** desktop, so `run.py` leaves them
out and they need `--take-over`. Do not run them while anyone uses the PC, or is
watching something on it:

| Script | |
|---|---|
| `tests/person.py button 40 --take-over` | real clicks, beside `tests/menus.py 35 0` |
| `tests/colleague.py 60 --take-over` | real typing, copying and switching, checked letter by letter, beside `tests/live.py 2 a=cross b=notes` |

Run the whole suite after changing how functions are hooked. One hooking library
passed most tests, then crashed every app that closed a menu.

## Releases

Pushing a tag such as `v0.1.0` builds, checks and publishes a draft release.
