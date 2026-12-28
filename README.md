# termite

Diagrams in the terminal that you walk with the arrow keys: flows, entity
relationship diagrams, service architectures.

A diagram is a Mermaid flowchart or entity relationship diagram, or a JSON file
of nodes and edges (see `examples/`). termite lays it out in layers and draws it as pixels where the terminal has a
graphics protocol (kitty, Ghostty, iTerm2, WezTerm, foot), and as box-drawing
characters everywhere else. Inside herdr, Zellij or screen it starts with
characters, as those keep the picture from the terminal; `m` switches.

## Install

On Linux and macOS:

    curl -fsSL https://raw.githubusercontent.com/blairjordan/termite/main/install.sh | sh

This downloads the latest [release](https://github.com/blairjordan/termite/releases),
checks it against its checksum and puts it in `~/.local/bin` (`TERMITE_BIN`
names another folder). Windows has a zip on the same page. To build it
yourself:

    cargo install --git https://github.com/blairjordan/termite

## Use

    termite view examples/checkout.mmd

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
choice of renderer; `--result file` writes
`{ action, selected, label }` on close.

## Mermaid

termite reads `flowchart` (or `graph`) and `erDiagram`. Mermaid has no place
for the text of the detail panel, so termite takes it from comments. GitHub and
every other Mermaid program skip those, and draw the same file as usual:

    flowchart TD
        api[API gateway] -->|writes| db[(Orders DB)]

        %% detail api: Checks the token, then routes the call.
        %% detail api: A second line for the same node.
        %% kind api: service

- `%% detail <id>: <text>` is shown while the node is selected. An id with
  spaces goes in double quotes. Avoid `{` and `}` in the text, as some Mermaid
  versions stop at them.
- `%% kind <id>: <kind>` picks the colour. Without it the kind is the node's
  class (`api:::service`), or its shape: a cylinder is a database and a diamond
  a decision.
- The tooltip of a `click` line is the detail of a node that has no other, and
  so is the comment of an entity's attribute.

A subgraph is not drawn: the panel says which one a node is in. `BT` is drawn as
`TB`, and `RL` as `LR`. Colours from `style` and `classDef` are not used.

## JSON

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
that picks the colour. An edge may also have:

- `from_count` and `to_count`: how many there are at each end, such as `1`,
  `0..1` or `0..*`
- `arrow`: `forward`, `none` or `both`. The default is `forward`, or `none` for
  an edge with counts
- `stroke`: `solid` (the default), `dotted` or `thick`

## With Claude Code

[claude-termite](https://github.com/blairjordan/claude-termite) is a Claude
Code plugin that gives Claude a tool to open a diagram in this viewer and
read back the node you picked. termite itself knows nothing of Claude: any
program can write a diagram file, run `termite view --result`, and read the
answer.

## Releasing

Set the version in `Cargo.toml`, then push a tag of the same name, such as
`v0.3.0`. The release workflow builds every system and publishes the files.

## Licence

[MIT](LICENSE): use it, change it and share it.
