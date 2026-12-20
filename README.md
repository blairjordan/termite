# termite

Diagrams in the terminal that you walk with the arrow keys: flows, entity
relationship diagrams, service architectures.

A diagram is a JSON file of nodes and edges (see `examples/services.json`).
termite lays it out in layers and draws it as pixels where the terminal has a
graphics protocol (kitty, Ghostty, iTerm2, WezTerm, foot), and as box-drawing
characters everywhere else. Inside herdr, Zellij or screen it starts with
characters, as those keep the picture from the terminal; `m` switches.

    cargo install --git https://github.com/blairjordan/claude-termite
    termite view examples/services.json

| Key | Does |
| --- | --- |
| arrows, `hjkl` | move to the nearest node that way |
| tab, shift-tab | next, previous node |
| enter | pick the node and close |
| `q`, esc | close |
| `+`, `-`, `0` | zoom (pixels only) |
| `m` | switch between pixels and characters |

Other commands: `termite print` writes the character drawing to standard
output, `termite render --out file.png` writes a PNG, and `termite check` says
whether a diagram is valid. `--mode text` or `--mode pixels` overrides the
choice of renderer; `--result file` writes `{ action, selected }` on close.

## The diagram

    {
      "title": "Order flow",
      "direction": "TB",
      "nodes": [
        { "id": "api", "label": "API", "kind": "service", "detail": "Shown in the side panel." },
        { "id": "orders", "kind": "table", "rows": ["id uuid PK", "total int"] }
      ],
      "edges": [{ "from": "api", "to": "orders", "label": "writes" }]
    }

`direction` is `TB` (top to bottom, the default) or `LR`. `kind` is free text
that picks the colour.

## The Claude Code mod

`mod/` is a Claude Code mod that gives Claude a `show` tool: asked for a
visual, Claude sends a diagram, the viewer takes the terminal, and the node
you pick with Enter goes back to Claude. `/termite` reopens the last diagram.
The mod runs `termite` from the `PATH`.
