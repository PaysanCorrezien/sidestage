# How Sidestage works

```mermaid
flowchart LR
  agent[Coding agent] -- MCP --> server[sidestage mcp]
  server -- named pipe --> host[Host process]
  subgraph desktop[Hidden Windows desktop]
    host --> app[Your app + sidestage_shim.dll]
    app --> child[Its child processes + shim]
  end
```

## A desktop per agent

Windows can hold several desktops in one session and shows one. Sidestage makes
a hidden one for each agent with `CreateDesktop`. A host process lives there,
takes commands on a named pipe, and owns a job object, so every app ends with it.

A second monitor would not do: all monitors of a desktop share one pointer and
one keyboard focus.

## Why there is a DLL

Windows sends no real keyboard or mouse input to a hidden desktop, and some
things belong to the whole session: global shortcuts and the clipboard. So the
host starts each app suspended and loads `sidestage_shim.dll` before the app's
own code runs. The DLL answers these calls for that agent alone:

| Call | Answer |
|---|---|
| `SendInput`, `keybd_event`, `mouse_event` | delivered to the agent's front window |
| `GetForegroundWindow`, `SetForegroundWindow` | the agent's front window |
| `GetCursorPos`, `GetAsyncKeyState`, mouse buttons in `GetKeyState` | the agent's own pointer and keys |
| `RegisterHotKey` | private; the agent's `key` tool triggers it |
| Low-level keyboard and mouse hooks | see only the agent's input |
| Copying the screen (`BitBlt`, `StretchBlt`) | draws the agent's own windows |
| Clipboard functions | the agent's own clipboard |
| `Shell_NotifyIcon` | listed by `tray` |
| `SwitchDesktop` | refused |
| Process creation | the child gets the DLL too, or is refused, with the exceptions below; never on your desktop |

The state behind the answers is a block of shared memory per desktop.

Three kinds of process run without the DLL: a browser's own sandboxed helpers,
build commands started by `relaunch`, and anything started with `--plain` or, for
children that cannot load it, `--loose`. They still start on the hidden desktop.

## Screenshots and controls

Each window draws itself with `PrintWindow`, and the host stacks the results.
WPF's GPU drawing does not reach `PrintWindow`, so WPF apps are steered to WPF's
own software drawing. Controls are read and pressed through UI Automation.

## Findings that cost us time

- A job object with any UI limit crashes Chromium's sandboxed pages.
- A UI limit on the clipboard still lets an app empty it. Apps get a window
  station handle without the clipboard right instead.
- UI Automation waits two seconds per action unless `AutoSetFocus` is off.
- A held Shift or Ctrl must stay in the app's own input queue until the app has
  handled the key.
- If someone clicks at the wrong instant, a menu on a hidden desktop can wait
  forever for a mouse button that was released elsewhere. Sidestage detects this
  and sends the release.
- Title bar buttons are drawn in one place and respond in another on a hidden
  desktop, so they are pressed through UI Automation.
- Listing every thread before patching functions, as hooking libraries do, took
  350 ms per process. The app is still suspended, so Sidestage skips it.

## Patching functions

`crates/shim/src/patch.rs` puts a five-byte jump at the start of each function.
Functions that still need the original keep a copy of their first instructions.
It copies only instruction forms it knows. If a Windows update brings another
one, nothing is patched and the app is refused, never started without the shim.
The page that holds the jumps is read-only once it is written.
