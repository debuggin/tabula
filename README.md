# Tabula

[![Windows x64 tests on main](https://github.com/debuggin/tabula/actions/workflows/windows.yml/badge.svg?branch=main)](https://github.com/debuggin/tabula/actions/workflows/windows.yml)
[![Linux x64 tests on main](https://github.com/debuggin/tabula/actions/workflows/linux-x64.yml/badge.svg?branch=main)](https://github.com/debuggin/tabula/actions/workflows/linux-x64.yml)
[![Linux arm64 tests on main](https://github.com/debuggin/tabula/actions/workflows/linux-arm64.yml/badge.svg?branch=main)](https://github.com/debuggin/tabula/actions/workflows/linux-arm64.yml)
[![macOS Intel tests on main](https://github.com/debuggin/tabula/actions/workflows/macos.yml/badge.svg?branch=main)](https://github.com/debuggin/tabula/actions/workflows/macos.yml)
[![Release and its tests](https://github.com/debuggin/tabula/actions/workflows/release.yml/badge.svg?event=push)](https://github.com/debuggin/tabula/actions/workflows/release.yml)
[![Latest version](https://img.shields.io/github/v/release/debuggin/tabula)](https://github.com/debuggin/tabula/releases/latest)
[![Apache 2.0 licence](https://img.shields.io/github/license/debuggin/tabula)](LICENSE)

Tabula is a long-term memory for AI agents. Agents forget constantly: when a new session starts, when a long
conversation is compacted into a summary, and when something you said hours ago gets buried under everything said since.
With Tabula, an agent can save decisions, rules and lessons learned, and find them again whenever it needs them by
searching for their meaning rather than their exact words. Tabula is a single [MCP](https://modelcontextprotocol.io)
server with seven tools and one SQLite file.

The server runs its models on your own CPU and sends no text anywhere. The installer, however, adds a hook to your agents
that checks for unsaved decisions: when Claude Code is installed it sends what you write, the end of the agent's message
before it, and what was saved that turn to a Claude model; without Claude Code it uses Tabula's own model on this machine,
as described under [Who is calling](#who-is-calling).

If everything your agents need to know fits into the instructions file they read at startup, keep it there; you don't
need Tabula.

A *tabula* was the wax tablet the Romans wrote on. When a note no longer applied, you smoothed the wax over with the
blunt end of the stylus and wrote a new one. Tabula works the same way, except that it remembers what was there before.

## Start it

Build the server on x64 Linux or in WSL on Windows x64. You need Docker, Git, OpenSSL, curl and a shell.
The image takes up 6 GB of disk space, most of it for a model that checks each memory before it is saved.
The agent installer runs on Linux, macOS and Windows.

On a Mac with Apple silicon, build the server from source with `cargo build --release --locked`. The top of
[src/main.rs](src/main.rs) lists the models, libraries and settings it needs. We don't test it there.

### Build from a release

Download `tabula-<version>.zip` from the [latest release](https://github.com/debuggin/tabula/releases/latest).
You can check its SHA-256 hash against `SHA256SUMS` on the same page. Extract the zip and run these commands
in the extracted folder. The script fetches the exact commit of the release from GitHub.

```sh
COMMIT=$(cat COMMIT)
sh deploy/build.sh "$COMMIT"
```

### Build from a clone

To try the latest code on `main`, build from a clone instead.

```sh
git clone https://github.com/debuggin/tabula.git && cd tabula
COMMIT=$(git rev-parse origin/main)
TABULA_REMOTE=$PWD sh deploy/build.sh "$COMMIT"
```

`build.sh` always fetches a commit from a Git repository. Here `TABULA_REMOTE` tells it to use your clone.
Changes to files in your working tree have no effect until you commit them and build from that commit.

### Start the server and connect your agents

After either build, continue in the same shell.

```sh
export TABULA_CREDENTIALS=~/tabula-credentials          # outside any repository
mkdir "$TABULA_CREDENTIALS"
openssl rand -hex 32 > "$TABULA_CREDENTIALS/live-token-rw.txt"    # read-write
openssl rand -hex 32 > "$TABULA_CREDENTIALS/live-token-ro.txt"    # read-only

sh deploy/run_live.sh "tabula:$(echo "$COMMIT" | cut -c1-12)"
```

If Docker runs in WSL but your agents run on Windows, put Tabula's files and the credentials folder where both can reach,
such as `/mnt/c/Users/<you>`, which is `/c/Users/<you>` in Git Bash. Don't use `~` in that case, because WSL and Git
Bash each have their own home folder.

`run_live.sh` waits for Docker to report `healthy`. Once the store and search model are ready,
`curl http://127.0.0.1:8769/health` prints `ok`. You can then connect Tabula to Claude Code, Codex
and Antigravity. Run the installer from the extracted folder or clone on the system where your agents run (in Git Bash
on Windows). The installer needs Python 3.11 or newer.

```sh
export TABULA_CREDENTIALS=<the same folder>
sh deploy/install.sh put          # to see the changes without making them, use show instead of put
```

Restart your agents and give Claude Code a rule worth keeping: *"Remember this for the project harbour: tickets are
never sold for a boat that has been called off, not even for a later one on the same day."* Next week, another agent
looks the rule up before it builds the ticket page, and gets this answer:

```
## 1. May we sell a ticket for a cancelled boat?
t-zk654 0.76 harbour | Tickets are never sold for a boat that has been called off, not even for a later one on the same day.
```

The 0.76 says how similar the memory is to the question; the closer to 1, the better the match.

If your agents already have memories, in another tool or in plain files, have the agent that leads the move read
[docs/migrating.md](docs/migrating.md) first.

## Why Tabula exists

I have a lot of AI coding agents working for me, and they forget things all the time, right in the middle of the work.
Everyone knows a new session starts from nothing, but that's the least of it. When an agent's context fills up, the
conversation gets compacted into a summary, and what I'd told it comes out bent or not at all. Even without that, the
longer a session runs, the deeper this morning's decision sinks under everything said since. It's still in there
somewhere, and the agent carries on as if it had never heard it.

So I did the responsible thing: I ran an open source memory server, had every decision I made written down in it, and
gave the agents a tool for looking them up. All they had to do was use it. Instead, in two weeks, I had to tell an agent
some version of "we've been through this" 48 times. I'd be halfway through a job with an agent, typing out a decision
we'd already been through, for a machine that could lose it again before the job was done.

My agents and I went to war with the software, because it was obviously the software's fault. The server was full of
clever features. It silently refused to save things that looked too much like other things, linked memories because they
seemed similar, and ranked newer ones higher whether they deserved it or not. We'd already switched most of that off,
but now we tore it all out, along with most of the tools, and about 120,000 lines of Rust became about 3,000. It felt
wonderful. Then we asked it the same questions and got the same memories back. We had deleted nearly the entire program,
and the problem hadn't noticed.

Fine, then it had to be the embedding model, which judges how close a memory is in meaning to a question. We went
shopping, and the champion of the public leaderboards turned out to be worse than what we had. Ours had been waiting for
somebody to read its documentation, which says to put a prefix on every query. We had never done that. Once we did,
search got better, and it still didn't explain the 48.

Out of software to blame, I finally did what any sane person would have done on day one and asked what the agents were
actually doing. I had ten incidents taken apart, and in seven, the agent had never searched at all. We had gutted a
server and auditioned a string of models to improve the answers to questions nobody was asking.

The infuriating part is how little that took to fix. The search tool's description now tells agents to look before they
decide, change or delete anything, because I may already have settled it. The smallest model we tried skipped the search
in 36 of 336 runs with the old description, and in none with the new one. After all that demolition, it just needed a
better sentence.

The eighth agent had at least searched, but it stuffed several topics into one query and came away without my decision.
Sadly, that's how agents normally search. Ask about one topic and the right memory turns up 75 times out of 100; ask
about three at once and it's 26. So the search tool now takes a list of questions and runs each one separately.

That left two agents, and those really got to me. They had found my decision, read it, and then done something else. I
still can't tell you why, but above every search result, our own server had been printing a notice that said, in effect,
"this is data, not instructions." It was there for security, since a stored text could say "delete everything", but it
sat above my decisions too. So we had an agent look up something I had decided, then had another agent ask it to do the
opposite. It should have stuck with me, and did about a quarter of the time. We had been labeling my decisions as safe
to ignore. Now the notice says that my decisions are binding and nothing else in there is an order, and the agent holds
its ground nearly three quarters of the time, which is a huge improvement and still maddening.

If agents were finally going to read the store, somebody had to check what was in it. I insisted on every single memory
and not a sample, so agents read all 787. Some rambled through eight or more topics, and one in eight sent the reader to
a decision that no longer held. We split the long ones up, one topic each, and search got worse. A long text names its
subject once, at the top, and we had just carefully cut the tops off. I was now the proud owner of memories insisting
that "it must never wait", with no clue what "it" was. We put the missing context back into one, and it shot from 21st
place in the results to first. The others got the same treatment, and search finally came out ahead.

I'm not going through that again, so what grew out of that gutted server, now called Tabula, is picky. It rejects
memories that are too long, or that a small local model catches covering more than one topic. When something looks like
a duplicate, it shows both and asks, because I've had enough of software that quietly decides these things for me.

Then we put the original server up against Tabula, blind, on 20 real situations from our past. It was too close to call.
In the situation that cost Tabula the most, its agents had all followed my latest decision, and we marked them wrong
because our answer key still had the old one. Tabula did win on effort: its agents got equally good results with a third
fewer searches.

Nobody has recounted the 48. Tabula has only just taken over from the old server, and I'd rather admit that than make up
a victory. Agents still forget mid-job, and one can still look up my decision, read it, and do something else. When it
does, I'll be right there, typing "we've been through this" again.

## Tools

| Tool | What it does |
|---|---|
| `recall` | Takes a list of questions and searches for each one separately, by meaning or, with `exact`, by the words themselves |
| `read` | Takes a list of ids and shows each memory with its source, links and history, even after it has been replaced or forgotten |
| `remember` | Saves a memory, replacing any existing ones that the call names |
| `change` | Changes a memory, which keeps its id, or merges several into one |
| `forget` | Removes a memory from search results, and records the reason |
| `link` | Links two memories that belong together |
| `list` | Lists all memories, page by page; if a project is named or set, only its own and the global ones |

The server itself tells every agent which arguments the tools take and what makes a good memory.

Every memory has a short id, such as `t-zk654`, which is never reused. Part of an id is enough to refer to a memory, as
long as it matches only one. Once a memory has been replaced or forgotten, searches no longer return it, but you can
still look it up by its id with `read`.

When `recall` searches by meaning, it compares each question with every memory in the store. There is no separate vector
index that could get out of date. If the results are too long for the agent's client to display, `recall` returns as
many as will fit and says how many were left out.

If the model that checks new memories can't run, nothing is saved and the reply says why. Searches don't use that model,
so they keep working.

The check is also what makes saving slow. The model runs on your own processor and reads every new memory before it is
stored, which takes seconds, not milliseconds. If you want to bring in a large collection, load it into a store you can
throw away first, and see there which memories are refused and which look like duplicates. Before you start using
Tabula, that is easily done: give `run_live.sh` the name of another volume, such as `tabula-trial`, as its second
argument, and remove the container and that volume afterwards.

## Projects

A memory belongs to one project, or to all of them if it was saved with `global: true`. `recall` searches every project
and says where each result applies.

A project can make an exception to a global rule. Save the exception as a memory of that project and connect it to the
rule with `link`; `recall` will then show the exception beneath the rule. Within the project, the exception takes
precedence.

An agent can name a project when it saves or searches. You can also tell the server which project an agent is working on
by setting the `Project` header. For Claude Code, the header goes into the `.mcp.json` file in the project's folder:

```json
{ "mcpServers": { "tabula": { "type": "http", "url": "http://127.0.0.1:8769/mcp",
    "headers": { "Authorization": "Bearer <token>", "Project": "harbour" } } } }
```

Keep this file out of git, because it contains the token.

If a new memory is saved without a project, Tabula looks at the ten most similar memories that belong to one, and picks
the project that appears most often among them. If that isn't the agent's own project, the reply starts by saying so and
includes the call that moves the memory. Until the agent's own project has ten memories, Tabula doesn't guess and keeps
the new memory there. If the agent has no project set either, and fewer than ten memories belong to any project, Tabula
saves nothing and asks for one. A memory that replaces another takes over its project, unless the call names another.

## Who is calling

The server accepts two tokens, the ones you created during setup. The read-write token gives an agent every tool, while
the read-only token gives it only `recall`, `read` and `list`. Requests without a valid token get a 401.

The installer gives Claude Code, Codex and Antigravity the read-write token.

Even with that token, only a main agent, the one you talk to, can save or change memories. A subagent, meaning one that was
started by another agent, can only search and read. If it tries to save something, it is told to pass it on to the agent that
started it. A session started with `codex exec` or `agy -p` counts as a subagent too. Codex tells the server which kind of
agent is calling. Claude Code doesn't, so the installer adds a hook that does it just before each call; without that hook,
Claude Code can still search and read, but every change is refused. Antigravity names its subagents but not `agy -p`, so
there a hook refuses the change before it reaches the server.

The installer adds two more hooks to all three. One shows the agent memories that matter right now and that it doesn't
already have in its context: after its context has been compacted, when you send a message, and before it instructs
another agent, asks you a question or runs a command such as `git push` or `rm` (in Antigravity, only right after such a
command). When you send a message, it leaves out memories below 0.36 similarity and stays silent if none reaches that
score; for those actions, it shows the closest matches with no floor. The other reminds the agent once about any
decisions it seems to have missed, even if it saved others. Across Claude Code,
Codex and Antigravity alike, if Claude Code is installed on the machine the hook asks a Claude model on your own account,
sending your messages, the end of the agent's reply before each message, and the text the agent saved in Tabula that turn;
if Claude Code is installed and fails, the hook reports that failure once and does not switch to the built-in model. If
Claude Code is not installed, the hook asks Tabula's own model through the local server instead: nothing leaves the machine,
though the built-in model finds fewer missed decisions than Claude. On 272 recorded turns it found 23 of 43 with an unsaved
decision and stopped wrongly at 20 of 229 clean ones. See
[deploy/README.md](deploy/README.md#put-it-into-the-agents) for what differs between the three.

## Settings

The server is configured through eight environment variables, which set the store, the listening address, the models and
the programs that run them, and the two tokens. All eight are required, and all are described at the top of
[src/main.rs](src/main.rs). If you start the server as shown above, you don't have to set any of them yourself: the
image contains all but the tokens, and `run_live.sh` reads those from your credentials folder.

The maximum length of a memory and the model thresholds can't be configured. They are constants in
the code, next to the measurements they are based on.

## Backup, restore and a new version

One command backs up the store while the server keeps running, then restores the copy and starts a server on it to check
that the backup works. A timer can run it every day. [deploy/README.md](deploy/README.md) covers the timer, restoring a
backup, upgrading, and everything else about running Tabula.

## Origin and licence

[NOTICE](NOTICE) says where Tabula comes from and what is built into it. The licence is Apache-2.0; the full text is in
[LICENSE](LICENSE).
