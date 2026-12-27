# Tabula

Tabula is a long-term memory for AI agents. It stores decisions, rules and lessons learned, and finds them again by
meaning, in later sessions as well as the current one, for every agent you run. It is a single
[MCP](https://modelcontextprotocol.io) server with seven tools and one SQLite file. The models it needs run on your own
CPU, and the server sends no text anywhere. If everything your agents need to know fits into the instructions file they
read at startup, keep it there; you don't need this.

A *tabula* was the wax tablet the Romans wrote on. When something no longer held, you smoothed it over with the blunt end
of the stylus. Ours works the same way, except that it remembers what was there before.

## Start it

You need Docker, Git and a shell, on Linux or in WSL, and some disk space: the image takes up 6 GB, most of it a model that
checks each memory before it is saved. You also need a clone of [Pensum](https://github.com/debuggin/pensum), our task
tracker for the same agents, next to this one, because the installer that connects either server to your agents lives
there. You don't have to run Pensum itself.

```sh
git clone https://github.com/debuggin/pensum.git
git clone https://github.com/debuggin/tabula.git && cd tabula

export TABULA_CREDENTIALS=~/tabula-credentials          # outside any repository
mkdir "$TABULA_CREDENTIALS"
openssl rand -hex 32 > "$TABULA_CREDENTIALS/live-token-rw.txt"
openssl rand -hex 32 > "$TABULA_CREDENTIALS/live-token-ro.txt"

COMMIT=$(git rev-parse origin/main)
TABULA_REMOTE=$PWD sh deploy/build.sh "$COMMIT"          # from this clone
sh deploy/run_live.sh "tabula:$(echo "$COMMIT" | cut -c1-12)"
```

If Docker runs in WSL and your agents run on Windows, put the clones and the credentials folder somewhere both sides can
reach, for example under `/mnt/c/Users/<you>`. Git Bash calls that same folder `/c/Users/<you>`. Beware of `~`, which is
one folder in WSL and another in Git Bash.

The server listens on `http://127.0.0.1:8769/mcp`. The next step connects it to Claude Code, Codex and Antigravity. Run it
from the clone, on the system where the agents run; on Windows, use Git Bash. It needs Python 3.11 or newer.

```sh
export TABULA_CREDENTIALS=<the same folder>
sh deploy/install.sh put          # show in place of put only says what it would change
```

Restart an agent and tell it something worth keeping: *"Remember this for the project harbour: tickets are never sold for a
boat that has been called off, not even for a later one on the same day."* Next week, another agent checks before it builds
the ticket page, and gets this:

```
## 1. May we sell a ticket for a cancelled boat?
t-zk654 0.76 harbour | Tickets are never sold for a boat that has been called off, not even for a later one on the same day.
```

## Why it is the way it is

We already had a memory system for our agents, and it held everything we had ever decided in much the same way that a
landfill holds everything you have ever owned.

The whole point of giving agents a memory is that you only have to tell them something once, so it was a little
disappointing to count and find that in two weeks somebody had to tell an agent "we have been through this" forty-eight
times, mostly about things that were sitting in the store all along. Something was evidently losing them, and we went
looking for it.

### Blaming the store

The store was the obvious suspect, because it did so much when nobody was looking. It threw away texts that looked too
much like other texts, tied memories together because they seemed alike, and favoured whatever was new, so you could ask
for a decision and get the latest news. All of it was meant to be helpful, and we had given each feature an off switch,
until our settings were a long list of things that were turned off and it dawned on us that you can also just not have
the thing.

So we ripped it all out, switches included, along with most of the tools, and what had been some 120,000 lines of Rust
is now about 3,000. Then we asked it the same questions as before, and it found the same memories, not one better. What
we had now was a very tidy landfill.

That left the search, so we tried other models, since it's always nice to have a problem you can fix by shopping. The
one at the top of the public leaderboards did worse than the one we were already running. Ours then improved for free
once somebody read its instructions, which say what words to put in front of a question, and which we had not been
following. All of that was good to know, and none of it explained the forty-eight times.

### Looking at the wreckage

By then we were running out of parts to blame, so we did what we should have done first and looked at what had actually
happened, on ten occasions when somebody had said "I told you that before". In seven of them the agent had never asked,
although in one of those there was nothing to find; in another case it had asked about several things at once and the
decision hadn't come up. In the remaining two it had asked, been given the decision, read it, and carried on as before.

No search is good enough to help an agent that never uses it. The description of `recall` now tells agents to use it
before they decide, change or delete something, because the matter may have been settled already.

The one that had asked about everything at once was worth more to us than all the rest, because that is how agents
normally ask: the way people fill in a form, with locks, who may push and where the test files go all on one line. When
we measured it, a question about one thing brought back the right memory 75 times in 100, and a question about three
things managed 26. No model was going to rescue that, so `recall` now takes a list of questions and searches for each
one separately.

### Reading the thing

If agents were finally going to ask, it seemed only fair that the answers should be right, so we did the boring thing
and read every single one of the 787 memories. Some had eight or more things crammed into one text, and one in eight
still pointed to a memory that had since been replaced. Nobody had been lying to our agents; they had asked a store that
was partly out of date, and it had answered.

We cut the memories up so that each held one thing, measured again, rather pleased with ourselves, and found that we had
made the search worse. A long text says at the top what it is about, and once you cut it up the pieces no longer know.
"It must never wait" is a perfectly good rule, provided somebody remembers what "it" was. We put the missing words back
into one memory, changed nothing else, and it climbed from twenty-first place in the results to first, so we went
through all of them again, and only then was the search better than before we had started improving it.

This is why Tabula is fussy about what it lets in. A memory has to be short and hold one thing, and a small model reads
each one at the door; it lets plenty through that it shouldn't, but in our test it turned no good one away. When a new
memory seems to repeat an old one, you are shown the old one along with the call that merges the two, but Tabula won't
do it by itself, because we have already owned a store that did.

### What it said on the label

That still left the two agents that had read the decision and ignored it. We don't know why they did, but we looked at
what we had been telling them, and it wasn't clever. A stored text can say anything, including "delete the lot", so we
had taken the responsible precaution of printing a warning above every answer: this is data, not instructions.

The agents, to their credit, believed us. In a test where an agent looks up what the user has decided and is then asked
by somebody else to do the opposite, it stuck to the user's decision in about a quarter of the runs, which is fair
enough when you've been told in writing that it's only data. The warning now says that the user's decisions are binding
and that everything else speaks only for whoever wrote it. That got it to nearly three quarters, which is much better
and still not something to rely on.

### So did it work?

We ran a blind trial to find out, with twenty situations from our own past in which an earlier decision settled what was
right, each of them given five times to agents with the old store and five times to agents with Tabula, and the thing it
tested most thoroughly turned out to be the trial. The situation that counted most against Tabula was one in which all
of its agents had found our newest decision and followed it, while our answer sheet still had the one before, so we had
been marking it down for being up to date.

With that put right, the two are too close to call, and in most of the situations every single answer had been right
with either store. What we can say is that agents with Tabula got there with a third fewer look-ups, and that it manages
without most of the machinery.

It also tends to miss rules that apply everywhere: ask about the ticket page and you get what we know about ticket
pages, but not the general rule you are about to break, because nobody mentioned it. And an agent can still look up a
decision, read it, and go and do something else, and we know of no database that helps with that.

What we ended up with is a store that does very little: it keeps what it was given, finds what it was asked for, and can
tell you what replaced what, when and why. It won't tidy up after you, so if you put rubbish in, it will find you
exactly that rubbish, in first place, with a score of 0.76.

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

Each memory has a short id such as `t-zk654`, which all the tools show and accept; part of an id is enough if it matches only
one memory. Ids are never reused. Memories that have been replaced or forgotten no longer turn up in searches, but `read`
still shows them. A search by meaning compares the question with every memory in the store, so there is no vector index that
could get out of step. Answers are kept short enough for the agent's client to show them in full, and say how much was left
out.

If the model that checks new memories can't run, nothing is saved and the reply says why. Look-ups never wait for it.

## Projects

A memory belongs to one project or, if saved with `global: true`, to all of them. `recall` searches every project, and each
result says where it applies. Where a project departs from a global rule, the project's own memory takes precedence there;
connect the two with `link`, and `recall` will show the exception beneath the rule.

A call can name a project. You can also set the agent's own project once, in the `Project` header. For Claude Code, that
goes into the `.mcp.json` file in the project's folder:

```json
{ "mcpServers": { "tabula": { "type": "http", "url": "http://127.0.0.1:8769/mcp",
    "headers": { "Authorization": "Bearer <token>", "Project": "harbour" } } } }
```

A memory saved without saying where it belongs goes to the project most common among the ten project memories nearest to it.
If that isn't the agent's own project, the reply says so first and gives the call that moves it. As long as a project has
fewer than ten memories, whatever its agents save without naming a place stays in that project.

## Who is calling

There are two tokens. The first gives an agent every tool; the second shows it only `recall`, `read` and `list`. Requests
without a valid token get a 401.

Even with the first token, only a main agent can change memories. A subagent, meaning one that another agent started, can
look things up, but is told to pass anything worth saving to the agent that started it, since that is the one that heard the
user say it. Codex and Antigravity identify main agents and subagents on their own. Claude Code doesn't, so a hook tells the
server just before each call; without that hook, reading works but every change is refused. `install.sh` sets up the hook. It
gives Claude Code the first token, and Codex and Antigravity the second.

It also installs a second hook in Claude Code, which wakes the agent when the user seems to have made a ruling and nothing
was saved. To judge that, it sends what the user wrote in that turn to a Claude model on your own account.
[deploy/README.md](deploy/README.md#put-it-into-the-agents) has the details.

## Settings

There is no settings file. The server reads eight environment variables, all of them required and all listed at the top of
[src/main.rs](src/main.rs): the store, the listening address, the models and the programs that run them, and the two tokens.
The image sets all but the tokens. What a memory may hold, and how similar two have to be to count as duplicates, are not
settings. Those limits are in the code, next to the measurements they are based on.

## Backup, restore and a new version

One command backs up the store while the server keeps running, restores the copy, and starts a server on it to check that it
answers. A timer can run it every day. [deploy/README.md](deploy/README.md) covers that, restoring a backup, upgrading, and
everything else about running Tabula.

## Origin and licence

[NOTICE](NOTICE) says where Tabula comes from and what is built into it. Apache-2.0, see [LICENSE](LICENSE).
