# Using jayt with an MCP client

`jayt mcp` is a local MCP server on standard input and output. By default it is read-only: it can read and convert files, answer questions from the spec, and read a radio, but it has no tool that writes to a radio.

Command line for a client that starts MCP servers as child processes (the path is wherever `jayt` is installed, for example `target/release/jayt` after `just build`):

```json
{
  "mcpServers": {
    "jayt": { "command": "/path/to/jayt", "args": ["mcp"] }
  }
}
```

Every tool description starts with its tier (`[read-only, file]`, `[read-only, lookup]`, `[read-only, radio]`, `[write, radio]`). Tools that change a document write a new file and refuse to overwrite one unless `force` is true. Radio tools need an explicit `port` (`radio_list_ports` shows the candidates).

## The write tier

```json
{
  "mcpServers": {
    "jayt-write": { "command": "/path/to/jayt", "args": ["mcp", "--allow-write", "--backup-dir", "/path/to/backups"] }
  }
}
```

`--allow-write` and `--backup-dir` go together; the directory must exist and be writable (any location you choose). The server then has three more tools:

| Tool | What it does |
|---|---|
| `radio_write_plan {port, file, all_blocks?, ex?, cat?, opt_ins?}` | The dry run of `jayt write` on a radio image file: same refusals (image formats only, `check` errors, write-path opt-ins only, the write-path gate). Opens no port, sends nothing. Returns the plan and a **plan token**. |
| `radio_set_setting {port, file, key, value}` | The same for one FTX-1 EX menu item (`key` is `PP-QQ-RR`). `file` is the image the item goes with: give the image read from that radio just before. Returns a plan token. |
| `radio_write {token}` | Writes with the plan of that token: backup into the server's backup directory, write, read-back and compare, like `jayt write --live`. The token is the confirmation. |

A plan token is single use, valid for 10 minutes, kept in the server only, and bound to the port, the radio, the sha256 of the image file and every option. `radio_write` refuses an unknown, used or expired token and a file that changed since the plan, before it opens anything.

**A live write to a real serial port is enabled for the FT-3185 and the FTX-1.** `radio_write` runs `jayt write --live` with the plan (a full backup read first, then the write, read-back and comparison); `radio_set_setting` plans one FTX-1 EX item that `radio_write` then sets the same way. The port must be a programming port of the plan's radio that the computer lists at write time, else the call ends with nothing opened; the tests run the write flow on the scripted transport only. `radio_set_channels` (partial block writes, ADR 0006) is not built and is not in the tool list. See `docs/SAFETY.md` ("The MCP server in this build").
