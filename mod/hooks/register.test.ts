import { expect, test } from 'claude-code/testing'

const TOOL = 'mcp__termite__show'
const DIAGRAM = {
  title: 'Two services',
  nodes: [
    { id: 'api', label: 'API' },
    { id: 'db', label: 'Orders table' },
  ],
  edges: [{ from: 'api', to: 'db' }],
}
const ran = (exitCode: number, stderr = '') => ({
  value: {
    exitCode,
    stdout: '',
    stderr,
    isStdoutTruncated: false,
    isStderrTruncated: false,
  },
})

test('the node the person picked goes back to the model', async ($, on) => {
  // Each hook here stands for the engine beneath the mod.
  const files = new Map<string, string>()
  const runs: (readonly string[])[] = []
  on('tool.register', () => ({ value: { tool: TOOL } }))
  on('command.register', () => ({ value: { command: 'termite' } }))
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('session.id', () => ({ value: 'abc' }))
  on('env.get', (_, e) => ({ value: e.name === 'HOME' ? '/home/me' : undefined }))
  on('fs.exists', (_, e) => ({ value: files.has(e.path) }))
  on('fs.write', (_, e) => {
    files.set(e.path, e.text)

    return { value: undefined }
  })
  on('fs.read', (_, e) => ({ value: files.get(e.path) ?? '' }))
  on('process.run', (_, e) => {
    runs.push(e.argv)
    // The viewer writes its answer where `--result` says.
    const at = e.argv.indexOf('--result')
    if (at > 0) {
      files.set(e.argv[at + 1] ?? '', '{"action":"pick","selected":"db"}')
    }

    return ran(0)
  })

  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  const answer = await $.tool.call({ tool: TOOL, ...DIAGRAM })

  expect(answer.result).toContain('picked "Orders table" (id db)')
  expect(runs[0]).toEqual(['termite', 'check', '-'])
  expect(runs[1]?.slice(0, 3)).toEqual([
    'termite',
    'view',
    '/home/me/.cache/termite/abc.json',
  ])
})

test('a diagram the viewer refuses is denied in its words', async ($, on) => {
  on('tool.register', () => ({ value: { tool: TOOL } }))
  on('command.register', () => ({ value: { command: 'termite' } }))
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('process.run', () => ran(1, 'Error: two nodes share the id "api"'))

  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  const answer = await $.tool.call({ tool: TOOL, ...DIAGRAM })

  expect(answer.isError).toBe(true)
  expect(answer.text).toContain('two nodes share the id')
})
