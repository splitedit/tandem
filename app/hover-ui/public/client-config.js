// Build client configuration from the running executable. Never include session tokens.
export function clientConfig(style, launch) {
  if (
    !launch ||
    typeof launch.command !== 'string' ||
    !launch.command ||
    /[\u0000-\u001f]/.test(launch.command) ||
    !Array.isArray(launch.args) ||
    launch.args.length !== 1 ||
    launch.args[0] !== 'mcp'
  )
    throw Error('Invalid local application command.')
  const command = launch.command.replace(/^\\\\\?\\(?=[a-z]:\\)/i, '')
  const args = ['mcp']
  if (style === 'toml')
    return `[mcp_servers.tandem]\ncommand = ${JSON.stringify(command)}\nargs = ["mcp"]`
  if (style === 'editor')
    return JSON.stringify({ servers: { tandem: { type: 'stdio', command, args } } }, null, 2)
  if (style === 'desktop') return JSON.stringify({ mcpServers: { tandem: { command, args } } }, null, 2)
  // The Antigravity CLI registers a server with one command. Quote the path
  // for a POSIX shell, or for PowerShell when it is a Windows path.
  if (style === 'antigravity') {
    const windows = /^[a-z]:\\/i.test(command)
    const quoted = windows ? `'${command.replace(/'/g, "''")}'` : `'${command.replace(/'/g, `'\\''`)}'`
    return `agy mcp add tandem -- ${quoted} mcp`
  }
  if (style === 'command') return command
  throw Error('Choose an MCP client format.')
}
