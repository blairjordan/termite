# termite

Diagrams Claude draws that you walk with the arrow keys.

Ask Claude to show a flow, an entity relationship diagram or a service
architecture. The mod gives Claude a `show` tool; a call opens the `termite`
viewer full screen in your terminal. Arrow keys move between nodes, a panel
shows the selected node's detail, Enter picks a node and hands it back to
Claude, and `q` closes. `/termite` opens the last diagram again, and
`/termite file.json` opens a diagram file.

The viewer draws pixels in terminals with a graphics protocol (kitty, Ghostty,
iTerm2, WezTerm, foot) and box-drawing characters everywhere else.

## Setup

The viewer is a separate Rust program that must be on your `PATH`:

    cargo install --git https://github.com/blairjordan/claude-termite
