# niri-hints

![Animated overview of niri-hints selecting a window across three monitors](niri-hints.svg)

Keyboard-driven window selection with numbered hints across workspaces and monitors for the niri Wayland compositor.

**Mod+O → type a number → jump to the window.**

Inspired by the Jump mode in [scroll](https://github.com/dawsers/scroll).

## Why?

I work with many windows in a horizontal layout, multiple workspaces, and three monitors. **Mod+O** gave me an overview, but I still had to navigate to the window I wanted.

niri-hints keeps the native overview and gives every open window a number. Type it to jump straight to that window, across workspaces and monitors.

## Features

- Native niri overview with transparent numbered lists on each monitor.
- Continuous numbering across all open windows.
- Automatically focus the selected window and close the overview.
- A red outline follows the current selection.
- **Enter** confirms, **Esc** cancels, **Backspace** corrects your input.
- Built with Rust, GTK4, and Layer Shell.
- No persistent background process or modifications to niri.

An unambiguous number selects immediately. If more digits could follow, niri-hints waits 900 ms. Press Enter to confirm immediately. With no number entered, Enter selects the currently highlighted window.

## Installation · Arch Linux

Tested with **niri 26.04**.

### Dependencies

```sh
sudo pacman -S --needed base-devel rust pkgconf gtk4 gtk4-layer-shell
```

### Build and install

```sh
git clone https://github.com/pixeledi/niri-hints.git
cd niri-hints
cargo build --release --locked
install -Dm755 target/release/niri-hints ~/.local/bin/niri-hints
```

### Configuration

Replace the existing `Mod+O` binding inside `binds { ... }` in `~/.config/niri/config.kdl`:

```kdl
Mod+O repeat=false { spawn "niri-hints"; }
```

Make sure `~/.local/bin` is in your niri session's `PATH`, or use the full binary path in the binding.

Validate your configuration:

```sh
niri validate
```

Press **Mod+O** and type a number.

## How it works

niri-hints displays numbered lists on each monitor while preserving niri's native [overview](https://github.com/niri-wm/niri/wiki/Overview).

The niri [IPC](https://github.com/niri-wm/niri/wiki/IPC) currently does not expose the zoomed-out window coordinates, so hints are displayed in lists instead of directly on window previews.

## License

MIT
