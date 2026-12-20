import type { EngineInterface, Register } from 'claude-code'

const TOOL = 'mcp__termite__show'
// The viewer is a separate program on the PATH: a Rust binary that lays the
// diagram out and draws it, as pixels where the terminal can.
const VIEWER = 'termite'
const INSTALL = 'cargo install --git https://github.com/blairjordan/claude-termite'

const DESCRIPTION = [
  'Shows the person a diagram they walk with the arrow keys: a flow, an entity',
  'relationship diagram, a service architecture, a state machine, a dependency',
  'graph. Call it when they ask to see, show, draw, map or visualise how things',
  'connect, instead of drawing boxes in text. It opens a full-screen viewer in',
  'their terminal and returns when they close it, saying which node they',
  'picked. Give every node a short label, a kind (service, database, table,',
  'queue, client, external, decision, step) and a detail of one to three',
  'sentences, which the viewer shows beside the selected node. Give a table its',
  'columns as rows. Keep to about 25 nodes: split a larger system into several',
  'diagrams.',
].join(' ')

const SCHEMA = {
  type: 'object',
  required: ['nodes'],
  properties: {
    title: { type: 'string', description: 'A few words naming the diagram.' },
    direction: {
      type: 'string',
      enum: ['TB', 'LR'],
      description:
        'TB, the default, flows top to bottom. LR flows left to right, which suits a pipeline.',
    },
    nodes: {
      type: 'array',
      minItems: 1,
      items: {
        type: 'object',
        required: ['id'],
        properties: {
          id: {
            type: 'string',
            description: 'Unique, short and stable: edges name it.',
          },
          label: { type: 'string', description: 'What the box says.' },
          kind: { type: 'string', description: 'Picks the colour.' },
          detail: {
            type: 'string',
            description: 'Shown beside the diagram while the node is selected.',
          },
          rows: {
            type: 'array',
            items: { type: 'string' },
            description: "Lines listed in the box, such as a table's columns.",
          },
        },
      },
    },
    edges: {
      type: 'array',
      items: {
        type: 'object',
        required: ['from', 'to'],
        properties: {
          from: { type: 'string', description: 'A node id.' },
          to: { type: 'string', description: 'A node id.' },
          label: { type: 'string', description: 'One or two words.' },
        },
      },
    },
    select: {
      type: 'string',
      description: 'The id of the node selected when the viewer opens.',
    },
  },
}

type DiagramNode = { id: string; label?: string }
type Diagram = { title?: string; nodes: DiagramNode[] }
type Outcome = { action: 'pick' | 'close'; selected: string }
type Shown =
  | { isShown: true; outcome: Outcome; diagram: Diagram }
  | { isShown: false; reason: string }

const reasonOf = (error: unknown): string =>
  error instanceof Error ? error.message : String(error)

/** Where this session's diagram and the viewer's answer are kept. */
async function paths($: EngineInterface) {
  const cache =
    (await $.env.get('XDG_CACHE_HOME')) ?? `${await $.env.get('HOME')}/.cache`
  const base = `${cache}/termite/${await $.session.id()}`

  return { diagram: `${base}.json`, outcome: `${base}.outcome.json` }
}

/** Hands the terminal to the viewer and reads back what the person did. */
async function show(
  $: EngineInterface,
  file: string,
  select?: string,
): Promise<Shown> {
  const { outcome } = await paths($)
  let diagram: Diagram
  try {
    diagram = JSON.parse(await $.fs.read(file))
  } catch (error) {
    return { isShown: false, reason: `cannot read ${file}: ${reasonOf(error)}` }
  }
  // An answer left by an earlier run is not this run's.
  if (await $.fs.exists(outcome)) await $.fs.remove(outcome)

  const argv = [VIEWER, 'view', file, '--result', outcome]
  if (select !== undefined) argv.push('--select', select)
  try {
    const ran = await $.process.run(argv, { terminal: true })
    if (ran.exitCode !== 0) {
      return { isShown: false, reason: `the viewer exited ${ran.exitCode}` }
    }

    return {
      isShown: true,
      outcome: JSON.parse(await $.fs.read(outcome)),
      diagram,
    }
  } catch (error) {
    return { isShown: false, reason: reasonOf(error) }
  }
}

const nameOf = (diagram: Diagram, id: string): string => {
  const label = diagram.nodes.find(node => node.id === id)?.label

  return label === undefined ? `"${id}"` : `"${label}" (id ${id})`
}

export const register: Register = on => {
  on('session.start', async ($, e, next) => {
    await $.tool.register({
      name: 'show',
      title: 'Diagram',
      description: DESCRIPTION,
      inputSchema: SCHEMA,
      // The model should reach for it unprompted when asked for a visual.
      isDeferred: false,
    })
    await $.command.register({
      name: 'termite',
      description: 'Open the last diagram again, or a diagram JSON file',
      argumentHint: '[file.json]',
    })

    return next(e)
  })

  on('tool.run', { tool: TOOL }, async ($, e) => {
    const { title, direction, nodes, edges, select } = e as Record<
      string,
      unknown
    >
    const text = JSON.stringify({ title, direction, nodes, edges })

    // The viewer judges the diagram first, where its words can come back:
    // with the terminal handed over, nothing it prints is read.
    let checked
    try {
      checked = await $.process.run([VIEWER, 'check', '-'], { stdin: text })
    } catch (error) {
      return {
        deny: `The termite viewer did not start (${reasonOf(error)}). The person installs it with: ${INSTALL}`,
      }
    }
    if (checked.exitCode !== 0) {
      return { deny: `The diagram was refused. ${checked.stderr.trim()}` }
    }

    const { diagram: file } = await paths($)
    await $.fs.write(file, text)
    const shown = await show(
      $,
      file,
      typeof select === 'string' ? select : undefined,
    )
    if (!shown.isShown) {
      const words = `The diagram is saved, and the viewer could not open here (${shown.reason}). The person opens it with /termite.`

      return { result: words }
    }

    const { outcome, diagram } = shown
    const words =
      outcome.action === 'pick'
        ? `The person walked the diagram and picked ${nameOf(diagram, outcome.selected)} with Enter: go on from that node. If their request does not say what they want of it, ask.`
        : `The person looked at the diagram and closed it without picking a node; the last one selected was ${nameOf(diagram, outcome.selected)}. They reopen it with /termite.`

    // A registered tool's result is text: the engine refuses an object.
    return { result: words }
  }).catch(() => ({
    deny: 'The termite mod failed while showing the diagram.',
  }))

  on('command.run', { command: 'termite' }, async ($, e) => {
    const file = e.args.trim() || (await paths($)).diagram
    if (!(await $.fs.exists(file))) {
      return {
        text:
          e.args.trim() === ''
            ? 'No diagram yet in this session: ask Claude to show one.'
            : `No file at ${file}.`,
      }
    }
    const shown = await show($, file)
    if (!shown.isShown) {
      return { text: `The viewer could not open: ${shown.reason}` }
    }
    const { outcome, diagram } = shown

    return {
      text:
        outcome.action === 'pick'
          ? `Picked ${nameOf(diagram, outcome.selected)} in the diagram.`
          : 'Diagram closed.',
    }
  })
}
