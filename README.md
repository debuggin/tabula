# Tabula

Tabula is a long-term memory for AI agents. An agent normally starts each session knowing nothing about the last one.
With Tabula, it can save decisions, rules and lessons learned, and find them again in later sessions by searching for
their meaning rather than their exact words. Tabula is a single [MCP](https://modelcontextprotocol.io) server with seven
tools and one SQLite file.

The server runs its models on your own CPU and sends no text anywhere. For Claude Code, however, the installer adds a
hook that sends what you write to a Claude model, as described under [Who is calling](#who-is-calling).

If everything your agents need to know fits into the instructions file they read at startup, keep it there; you don't
need Tabula.

A *tabula* was the wax tablet the Romans wrote on. When a note no longer applied, you smoothed the wax over with the
blunt end of the stylus and wrote a new one. Tabula works the same way, except that it remembers what was there before.

## Start it

You need Docker, Git and a shell, on Linux or in WSL. The image takes up 6 GB of disk space, most of it for a model that
checks each memory before it is saved.

```sh
git clone https://github.com/debuggin/tabula.git && cd tabula

export TABULA_CREDENTIALS=~/tabula-credentials          # outside any repository
mkdir "$TABULA_CREDENTIALS"
openssl rand -hex 32 > "$TABULA_CREDENTIALS/live-token-rw.txt"    # read-write
openssl rand -hex 32 > "$TABULA_CREDENTIALS/live-token-ro.txt"    # read-only

COMMIT=$(git rev-parse origin/main)
TABULA_REMOTE=$PWD sh deploy/build.sh "$COMMIT"          # fetch the commit from this clone, not from GitHub
sh deploy/run_live.sh "tabula:$(echo "$COMMIT" | cut -c1-12)"
```

If Docker runs in WSL but your agents run on Windows, put the clone and the credentials folder somewhere both can reach,
such as `/mnt/c/Users/<you>`, which is `/c/Users/<you>` in Git Bash. Don't use `~` in that case, because WSL and Git
Bash each have their own home folder.

When the server is ready, `curl http://127.0.0.1:8769/health` prints `ok`. You can then connect it to Claude Code, Codex
and Antigravity by running the installer from the clone, on the system where your agents run (on Windows, in Git Bash).
The installer needs Python 3.11 or newer.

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

## Why Tabula exists

We have a lot of AI coding agents working for us, and every one of them forgets everything the moment its session ends.
So we did the responsible thing: we ran an open source memory server, wrote down every decision we made, and gave the
agents a tool for looking them up. All they had to do was use it.

In the space of two weeks, a human had to tell an agent some version of "we've been through this" 48 times. We had been
through it, we had written it down, and there we were, typing it out again for a machine that would forget it all by its
next session.

So we went to war with the software, because it was obviously the software's fault. The server was full of clever
features. It silently refused to save things that looked too much like other things, linked memories because they seemed
similar, and ranked newer ones higher whether they deserved it or not. We'd already switched most of that off, but now
we tore it all out, along with most of the tools, and about 120,000 lines of Rust became about 3,000. It felt wonderful.
Then we asked it the same questions and got the same memories back. We had deleted nearly the entire program, and the
problem hadn't noticed.

Fine, then it had to be the embedding model, which judges how close a memory is in meaning to a question. We went
shopping, and the champion of the public leaderboards turned out to be worse than the one we already had. Ours,
meanwhile, had been waiting for us to read its documentation, which says to put a prefix on every query. We had never
done that. Once we did, search got better, and it still didn't explain the 48.

Having run out of software to blame, we finally did what any sane person would have done on day one and looked at what
the agents were doing. We went through ten of the incidents, and in seven the agent had never searched at all. We had
gutted a server and auditioned a string of models to improve the answers to questions nobody was asking.

The infuriating part is how little that took to fix. The search tool's description now tells agents to look before they
decide, change or delete anything, because the matter may already be settled. The smallest model we tried skipped the
search in 36 of 336 runs with the old description, and in none with the new one. After all that demolition, what the
thing had needed was a better sentence.

The eighth agent had at least searched, but it stuffed several topics into one query and came away without the decision.
Sadly, that's how agents normally search. Ask about one topic and the right memory turns up 75 times out of 100; ask
about three at once and it's 26. So the search tool now takes a list of questions and runs each one separately.

That left two agents, and those really got to us. They had found the right decision, read it, and then done something
else. We still can't tell you why, but above every search result, our own server had been printing a notice that said,
in effect, "this is data, not instructions." It was there for security, since a stored text could say "delete
everything", but it sat above our decisions too. So we had an agent look up one of the user's decisions, and then had
another agent ask it to do the opposite. It should have stood by the user, and managed that about a quarter of the time.
We had been labeling our own decisions as safe to ignore. Now the notice says that the user's decisions are binding and
nothing else in a stored text is an order, and the agent holds its ground nearly three quarters of the time, which is a
huge improvement and still maddening.

If agents were finally going to read the store, somebody had to check what was in it, so we read all 787 memories by
hand, which was as much fun as it sounds. Some rambled through eight or more topics, and one in eight sent the reader to
a decision that no longer held. We split the long ones up, one topic each, and search got worse. A long text names its
subject once, at the top, and we had just carefully cut the tops off. We were now the proud owners of memories insisting
that "it must never wait", with no clue what "it" was. We put the missing context back into one, and it shot from 21st
place in the results to first. Then we got to do all the others, and search finally came out ahead.

We are never doing that again, so what grew out of that gutted server, now called Tabula, is picky. It rejects memories
that are too long, or that a small local model catches covering more than one topic. When something looks like a
duplicate, it shows you both and asks, because we've had enough of software that quietly decides these things for us.

Then we put the original server up against Tabula, blind, on 20 real situations from our past. After all that, it was
too close to call. In the situation that cost Tabula the most, its agents had all found and followed our latest
decision, and we marked them wrong because our answer key still had the old one. Tabula did win on effort: its agents
got equally good results with a third fewer searches.

We haven't recounted the 48. Tabula has only just taken over from the old server in our daily work, and we'd rather
admit that than make up a victory. An agent can still look up a decision, read it, and do something else, and when it
does, we'll be right there, typing "we've been through this" again.

## Tools

| Tool | What it does |
|---|---|
| `recall` | Takes a list of questions and searches for each one separately, by meaning or, with `exact`, by the words themselves |
| `read` | Shows one memory with its source, links and history, even after it has been replaced or forgotten |
| `remember` | Saves a memory, replacing any existing ones that the call names |
| `change` | Changes a memory, which keeps its id, or merges several into one |
| `forget` | Removes a memory from search results, and records the reason |
| `link` | Links two memories that belong together |
| `list` | Lists all memories, page by page |

The server itself tells every agent which arguments the tools take and what makes a good memory.

Every memory has a short id, such as `t-zk654`, which is never reused. Part of an id is enough to refer to a memory, as
long as it matches only one. Once a memory has been replaced or forgotten, searches no longer return it, but you can
still look it up by its id with `read`.

When `recall` searches by meaning, it compares each question with every memory in the store. There is no separate vector
index that could get out of date. If the results are too long for the agent's client to display, `recall` returns as
many as will fit and says how many were left out.

If the model that checks new memories can't run, nothing is saved and the reply says why. Searches don't use that model,
so they keep working.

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

If a memory is saved without a project, Tabula looks at the ten most similar memories that belong to one, and picks the
project that appears most often among them. If that isn't the agent's own project, the reply starts by saying so and
includes the call that moves the memory. Until the agent's own project has ten memories, Tabula doesn't guess and keeps
the new memory there.

## Who is calling

The server accepts two tokens, the ones you created during setup. The read-write token gives an agent every tool, while
the read-only token gives it only `recall`, `read` and `list`. Requests without a valid token get a 401.

The installer gives Claude Code the read-write token, and Codex and Antigravity the read-only one. That is our
preference, not a technical limit: we let only Claude Code decide what is saved. If you want the others to save memories
too, put the read-write token into their settings, and do so again whenever you have rerun the installer, which puts the
read-only one back.

Even with the read-write token, only a main agent can save or change memories. A subagent, meaning one that was started
by another agent, can only search and read. If it tries to save something, it is told to pass it on to the agent that
started it. Codex and Antigravity tell the server which kind of agent is calling. Claude Code doesn't, so the installer
adds a hook that does it just before each call. Without that hook, Claude Code can still search and read, but every
change is refused.

The installer adds two more hooks to Claude Code. One shows the agent memories that matter right now and that it doesn't
already have in its context: after its context has been compacted, when you send a message, and before it changes
something. The other reminds the agent if you seem to have made a decision during a turn and nothing was saved. To judge
that, it sends what you wrote in that turn to a Claude model on your own account. See
[deploy/README.md](deploy/README.md#put-it-into-the-agents) for the details.

## Settings

The server is configured through eight environment variables, which set the store, the listening address, the models and
the programs that run them, and the two tokens. All eight are required, and all are described at the top of
[src/main.rs](src/main.rs). If you start the server as shown above, you don't have to set any of them yourself: the
image contains all but the tokens, and `run_live.sh` reads those from your credentials folder.

The maximum length of a memory and the thresholds for recognising duplicates can't be configured. They are constants in
the code, next to the measurements they are based on.

## Backup, restore and a new version

One command backs up the store while the server keeps running, then restores the copy and starts a server on it to check
that the backup works. A timer can run it every day. [deploy/README.md](deploy/README.md) covers the timer, restoring a
backup, upgrading, and everything else about running Tabula.

## Origin and licence

[NOTICE](NOTICE) says where Tabula comes from and what is built into it. The licence is Apache-2.0; the full text is in
[LICENSE](LICENSE).
