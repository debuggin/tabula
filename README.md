# Tabula

A memory for AI agents: what was decided, ruled and learned, found again by its meaning. It is an
[MCP](https://modelcontextprotocol.io) server over HTTP and nothing else. One program, one SQLite file, and two models
that run on the processor, one to find memories and one to check new ones; no text leaves the machine.

## The tools

| Tool | What it does |
|---|---|
| `recall` | Takes a list of questions, searches each alone, by meaning or for the exact words |
| `read` | One memory with its links and its history |
| `remember` | Saves a memory, also in the place of others, which it names; the answer says when it is probably a duplicate, and names those that are very near it |
| `change` | Changes a memory; it keeps its id, the old text goes to its history. It can take the place of others too |
| `forget` | Takes a memory out of what is found, with a reason |
| `link` | Ties two memories that belong together |
| `list` | Goes through all of them, page by page |

The store gives each memory its id, `t-` and five signs drawn at random, and never the same one twice, also not that of a
memory that is gone. Any part of it will do where only one memory has it; where several do, they are named.

Nothing changes a memory but these calls. A memory that is replaced or forgotten is no longer found; `read` still shows it
and says when, why and by what it was replaced.

A text is refused, with the reason, when it has more than 720 characters or holds more than one thing. The second is judged by
a model, [SenseNova Decision 4B](https://huggingface.co/sensenova/SenseNova-Decision-4B), which would rather let one pass: of 50
such texts it found 22, and it refused none of 50 good ones. It takes 3 GB and runs only while memories are saved; looking
something up never waits for it. Without it nothing is saved.

A memory belongs to one project or is global, never both. `recall` searches all projects, and each answer names its place;
where a global memory and a project's own differ, the project's holds there.

What is saved goes to the project the call names, or, with `global: true`, to every one. When the call says neither, it goes to
the project that most of the ten nearest memories are in; when that is not the agent's own, the answer begins with it and gives
the call that moves it. While the agent's own project has fewer than ten memories, everything it saves without a place stays
there. An agent's settings name its project, and `list` shows that project's memories and the global ones:

```json
{
  "mcpServers": {
    "tabula": {
      "type": "http",
      "url": "http://127.0.0.1:8769/mcp",
      "headers": { "Authorization": "Bearer <token>", "Project": "<project>" }
    }
  }
}
```

There are two tokens: one for every tool, one for `recall`, `read` and `list` only.

Only a main agent changes memories. One that it started looks them up, also with the first token, and is told to take what
should be saved to the agent that started it. Codex and Antigravity say by themselves which of the two calls. For Claude Code
a hook says it just before the call; it stands once in the `settings.json` of each account, and without it nothing is changed:

```json
{ "hooks": { "PreToolUse": [ { "matcher": "mcp__tabula__.*", "hooks": [
    { "type": "http", "url": "http://127.0.0.1:8769/caller",
      "headers": { "Authorization": "Bearer $TABULA_TOKEN" }, "allowedEnvVars": ["TABULA_TOKEN"] } ] } ] } }
```

[deploy/install.sh](deploy/README.md#putting-it-into-the-agents) puts all of this into the settings of each agent.
The matcher has the name the server has in the settings. Codex shows an agent the tools from the start only with
`direct_only_tool_namespaces = ["mcp__tabula"]` below `[features.code_mode]` in its `config.toml`.

## The code

| File | What it holds |
|---|---|
| `src/main.rs` | The settings (environment variables), the HTTP side and the tokens |
| `src/mcp.rs` | The protocol |
| `src/caller.rs` | Which agent calls, the main one or one that it started |
| `src/tools.rs` | The seven tools: their texts and their answers |
| `src/store.rs` | The SQLite file: memories, links, history, both searches; its settings |
| `src/store/find.rs` | Which memory an id means |
| `src/ids.rs` | How ids are made, and which tool made one; the same file in [Pensum](https://github.com/debuggin/pensum) |
| `src/store/schema.sql` | The tables, with what each key, index, view and check is for |
| `src/embed.rs` | The embedding model |
| `src/broad.rs` | The model that says whether a text holds more than one thing and whether two say the same, and the program that runs it |
| `deploy/` | Building, running, backing up: see [deploy/README.md](deploy/README.md) |

Everything waits as a coroutine and nothing is locked: one task owns the model and one owns the store, and the others send them
their work. SQLite alone knows only calls that wait for the disk; they run off the threads that serve.

`cargo test` runs the tests. A question is compared with the vector of every memory. When a new version makes vectors in
another way (`WAY` in `src/embed.rs`), it makes all of them anew at its first start, before it serves. When it has newer
tables, it copies the store and brings it to them at its first start, all of it or nothing (`src/store/moves.rs`); an older
version refuses the file from then on.

## Origin

This began as [Uteke](https://github.com/codecoradev/uteke) v0.24.2 (commit `9e03c754`), Copyright 2026 ajianaz, under the
Apache License 2.0, and was then changed throughout. The licence is in [LICENSE](LICENSE).
