# Sidestage

Private Windows desktops for coding agents. Several agents can click, type and
test real apps at the same time, while you keep using your PC.

![Someone answers mail on the main screen while three agents work on their own hidden desktops](docs/images/sidestage.gif)

Each agent gets a hidden desktop with its own mouse pointer, keyboard focus,
shortcuts, clipboard and tray icons. It all runs in your one Windows session: no
virtual machine, driver, remote desktop or administrator rights.

## Install

Windows 11, 64-bit. Download the zip from
[Releases](https://github.com/PaysanCorrezien/sidestage/releases) and unpack it.
Keep `sidestage.exe` and `sidestage_shim.dll` in the same folder. Then add the
MCP server to your agent:

```
claude mcp add desktop -- C:\path\to\sidestage.exe mcp
codex mcp add desktop -- C:\path\to\sidestage.exe mcp
```

Now ask for something like "open the app on your private desktop and check the
settings page".

## Change, rebuild, look

`relaunch` closes the app, runs your build, opens the app again in the same
place, and gives the agent a screenshot. If the app asks about unsaved work, or
stays in the tray, it stops there until the agent answers or says `force`. For the small WPF app in
[examples/notes](examples/notes) that takes about 2.5 seconds.

| Before | After one `relaunch` |
|---|---|
| ![Blue button, Field notes](docs/images/before.png) | ![Orange button, Release checklist](docs/images/after.png) |

If the build fails, the agent gets the end of the build output instead.

## Tools

| To | Tools |
|---|---|
| Run apps | `launch`, `relaunch`, `open_url`, `quit`, `output` |
| Look | `screenshot`, `elements`, `windows`, `read_text`, `wait_for` |
| Act | `click`, `type_text`, `key`, `scroll`, `drag`, `move`, `invoke`, `set_value` |
| Manage windows | `activate`, `place`, `close`, `tray`, `tray_click` |
| Other | `screen_info`, `read_clipboard`, `wait` |

`click`, `invoke` and `tray_click` wait for the window's controls to settle and
say which ones changed, so agents need fewer screenshots.

The basics also work from a terminal:

```
sidestage create demo
sidestage launch demo -- notepad.exe
sidestage type demo "Hello"
sidestage screenshot demo hello.png
sidestage destroy demo
```

Run `sidestage` alone for every command. `{profile}` in a command becomes the
desktop's private folder.

## What works

Tested with Win32 apps, WPF, Chrome, Edge, Electron (VS Code) and a GPU-drawn
Rust app.

| Not supported | |
|---|---|
| 32-bit apps | `--plain` runs them without their own input and clipboard |
| Apps run as administrator, UAC prompts | |
| Store apps, and links handed to a program that is already running | they can open on your own desktop |
| Separate sound per agent | speakers and microphone are shared |
| Drag and drop between apps, raw input, most games | |

Expect about 300 MB of memory for each agent with a browser. An agent gets no new
desktop with less than 500 MB free.

A desktop, its apps and its private folder last as long as the agent's session,
and its apps close after 15 idle minutes. Save anything worth keeping elsewhere.

**This is not a security boundary.** It keeps agents out of your way, not away
from your files: their apps run as you.

## Build it yourself

This needs [Rust](https://rustup.rs) and the Visual Studio C++ build tools:

```
cargo build --release
```

Both files are then in `target\release`.

## Settings

| Variable | Default | |
|---|---|---|
| `SIDESTAGE_IDLE_MINUTES` | 15 | an unused agent desktop closes after this |
| `SIDESTAGE_LEAST_MB` | 500 | free memory an agent needs to get a desktop |

## More

- [How it works](docs/how-it-works.md)
- [Contributing](CONTRIBUTING.md)
- [Security](SECURITY.md)

MIT licence. `crates/shim/minhook` is
[MinHook](https://github.com/TsudaKageyu/minhook), under BSD-2-Clause.
