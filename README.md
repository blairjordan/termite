# termite

Diagrams in the terminal that you walk with the arrow keys: flows, service
architectures, entity relationships, sequences, states, classes, plans, boards,
mind maps and charts. A node may open into a diagram of its own.

A diagram is a Mermaid file, or a JSON file of nodes and edges (see
`examples/`). termite draws it as pixels where the terminal has a graphics
protocol (kitty, Ghostty, iTerm2, WezTerm, foot), and as box-drawing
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
| enter | open the node's own diagram, or pick the node and close |
| space | pick the node and close, whether it opens or not |
| esc, backspace | go back to the diagram this one was opened from |
| `q` | close; esc does too in the first diagram |
| `+`, `-`, `0` | zoom (pixels only) |
| `m` | switch between pixels and characters |

Other commands: `termite print` writes the character drawing to standard
output. With `--width` and `--height` it fits the room it is given. A diagram
that is too wide is turned to run the other way, drawn closer together, and has
its wide ranks broken over several rows. Then its labels are wrapped and its
rows left out, and only then is it written as a list. The viewer does the same
in a narrow terminal when it draws characters. `--json` gives the lines as
coloured runs for another program to draw. `termite render --out file.png`
writes a PNG, and `termite check` says whether a diagram is valid. `--mode text` or `--mode pixels` overrides the
choice of renderer; `--result file` writes
`{ action, selected, label, path }` on close, where `path` names the nodes opened
on the way.

A drawing takes a few milliseconds.

## Mermaid

| Diagram | Begins with | What you walk |
| --- | --- | --- |
| Flowchart, with subgraphs | `flowchart`, `graph` | nodes |
| Entity relationship | `erDiagram` | entities |
| Sequence | `sequenceDiagram` | participants, messages and notes |
| State | `stateDiagram-v2` | states |
| Class | `classDiagram` | classes |
| Git graph | `gitGraph` | commits |
| Pie, as bars | `pie` | slices |
| XY chart | `xychart-beta` | categories |
| Mind map | `mindmap` | ideas |
| Timeline | `timeline` | periods and events |
| Gantt chart | `gantt` | tasks and milestones |
| C4 | `C4Context`, `C4Container`, `C4Component`, `C4Dynamic`, `C4Deployment`, `c4-beta` | people, systems, containers and components |
| Kanban board | `kanban` | columns and cards |
| Treemap | `treemap-beta` | sections and what is in them |
| Quadrant chart | `quadrantChart` | points |

Mermaid has no place for the text of the detail panel, so termite takes it from comments. GitHub and
every other Mermaid program skip those, and draw the same file as usual:

    flowchart TD
        api[API gateway] -->|writes| db[(Orders DB)]

        %% detail api: Checks the token, then routes the call.
        %% detail api: A second line for the same node.
        %% kind api: service

- `%% detail <id>: <text>` is shown while the node is selected. The detail of a
  subgraph is shown for every node in it. An id with spaces may go in double
  quotes. Avoid `{` and `}` in the text, as some Mermaid
  versions stop at them.
- `%% kind <id>: <kind>` picks the colour. Without it the kind is the node's
  class (`api:::service`), or its shape: a cylinder is a database and a diamond
  a decision.
- The tooltip of a `click` line is the detail of a node that has no other, and
  so is the comment of an entity's attribute.

### A diagram inside a node

A node marked `[+]` opens into a diagram of its own, of any type. Write that in
comments after the node, or name a file beside this one:

    %% inside api
    %%   sequenceDiagram
    %%     web->>gateway: GET /orders
    %%     gateway->>tokens: Is this token good?
    %%     %% detail message 2: Kept for a minute.
    %% end inside

    %% inside db: shop.mmd

An inner diagram may have others inside it, each with one more `%%`. Try
`termite view examples/inside.mmd`, or `examples/bank.mmd` for a C4 system, its
containers and their components.

A section of a treemap opens without any comment, into a map of what is in it.
What is too small for a tile is named below the map, and has more room there.

### Ids

- In a sequence diagram the messages are `message 1`, `message 2` and so on,
  and the notes `note 1`. In a pie or an XY chart the id is the label,
  and so it is in a mind map, a timeline and a Gantt chart where nothing else is
  given. A second one that says the same has a 2 after it.

- A note in a state or a class diagram is shown in the panel of what it is
  about, and not in the drawing.

- What a C4 element is for is shown in the panel, and so is what a relation is
  made with. `Rel_Up` and its like are drawn as `Rel`.
- A card on a board has the colour of its `priority`. Its `ticket` and who it is
  `assigned` to are under its words. These go in `@{ }` as Mermaid has it, or in
  lines of their own further in than the card.

A `direction` inside a subgraph is not used, and neither are colours from
`style` and `classDef`. A Gantt chart has no line for today.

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

A node with a `group` is drawn in a box of that name. `groups` is a list of
`{ id, label, parent, detail }` for those that need more than a name, and an
edge may name a group in place of a node.

A node's `inside` is the diagram it opens into: an object like this one, a text
of Mermaid, or the name of a file.

`direction` is `TB` (top to bottom, the default), `LR`, `BT` or `RL`. `kind` is free text
that picks the colour. An edge may also have:

- `detail`: more about it, for the panel of the nodes it joins
- `from_count` and `to_count`: how many there are at each end, such as `1`,
  `0..1` or `0..*`
- `arrow`: `forward`, `back`, `none` or `both`. The default is `forward`, or
  `none` for an edge with counts
- `head`: `arrow` (the default), `triangle`, `diamond` or `open-diamond`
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
