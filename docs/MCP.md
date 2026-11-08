# Using jayt with an MCP client

`jayt mcp` is a local MCP server on standard input and output. This build is read-only: it can read and convert files, answer questions from the spec, and read a radio, but it has no tool that writes to a radio.

Command line for a client that starts MCP servers as child processes (the path is wherever `jayt` is installed, for example `target/release/jayt` after `just build`):

```json
{
  "mcpServers": {
    "jayt": { "command": "/path/to/jayt", "args": ["mcp"] }
  }
}
```

Every tool description starts with its tier (`[read-only, file]`, `[read-only, lookup]`, `[read-only, radio]`). Tools that change a document write a new file and refuse to overwrite one unless `force` is true. Radio tools need an explicit `port` (`radio_list_ports` shows the candidates). See `docs/SAFETY.md` ("The MCP server in this build").
