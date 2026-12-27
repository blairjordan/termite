# termite

Diagrams in the terminal that you walk with the arrow keys: flows, entity
relationship diagrams, service architectures.

A diagram is a JSON file of nodes and edges (see `examples/services.json`).
termite lays it out in layers and draws it as pixels where the terminal has a
graphics protocol (kitty, Ghostty, iTerm2, WezTerm, foot), and as box-drawing
characters everywhere else. Inside herdr, Zellij or screen it starts with
characters, as those keep the picture from the terminal; `m` switches.

    cargo install --git https://github.com/blairjordan/termite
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
output. With `--width` and `--height` it fits the room it is given: a diagram
that is too large is turned to run the other way, then drawn with wrapped
labels and no rows, then written as a list of links. `--json` gives the lines
as coloured runs for another program to draw. `termite render --out file.png` writes a PNG, and `termite check` says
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

## With Claude Code

[claude-termite](https://github.com/blairjordan/claude-termite) is a Claude
Code plugin that gives Claude a tool to open a diagram in this viewer and
read back the node you picked. termite itself knows nothing of Claude: any
program can write a diagram file, run `termite view --result`, and read the
answer.
