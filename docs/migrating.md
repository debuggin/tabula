# Migrating to Tabula

This guide is for the agent that moves other agents' memories to Tabula, from another memory tool or from plain files.
By the end, every agent uses Tabula, nothing an agent reads still refers to the old store, and the memories are true,
clearly worded and in the right place.

That last part takes most of the work. When we migrated our own store, loading the data took minutes, while reviewing it
took far longer and mattered far more. About one memory in four turned out to be wrong. After the switch we also found
that not one of our 1,579 memories still said where it came from, because our loading program had dropped the field.
Each such gap now has a step in this guide that prevents it.

You will back up the old store and convert it to one plain form, correct the memories, review the result as a whole,
load it into a trial store and check it, switch over, and clean up. The old store stays in service until the switchover,
so nobody's work is interrupted before then. [Getting the data out of the old
tools](#getting-the-data-out-of-the-old-tools), at the end, covers the tools you are most likely to come from, and any
other.

## If the old tool holds tasks as well

Some tools keep tasks next to memories. Beads does, and claude-mem notes next steps in its session summaries. Tabula
holds memories only, and this guide moves nothing else, so **the tasks must be kept**:

- Back up everything the tool holds, but convert only the memories.
- Leave the tool running for its tasks until they have a new home. Wherever this guide says to stop, remove or delete
  the old tool, do that only to its memories: take out the instructions that tell agents to save or search memories
  there.
- Don't give the name of its server to Tabula's installer. The installer would remove the server from every agent's
  settings, and the agents could no longer reach their tasks.

## What you need

You need what the [README](../README.md#start-it) lists, plus Python 3.11 or newer. The server and the trial run where
Docker does, on Linux or in WSL, and so do the commands in this guide. Nobody has tried them on macOS. Only the
installer runs where the agents do, on Linux, on macOS or, in Git Bash, on Windows.

On Windows, agents that don't run inside WSL keep their settings and conversations in your Windows user folder, which
WSL shows as `/mnt/c/Users/<you>`. In that case, use that folder wherever this guide says `~`. If you have agents in
both places, look in both.

Work in a single directory outside any repository. It will hold private data, so never commit or upload anything from
it, and check that nobody else can read it, as [Back up](../deploy/README.md#back-up) explains for every system. Do the
same for each folder that holds a backup. Commands that read a project, such as `git log`, are the exception: run them
in the project's folder, and write what they export to your working directory.

```sh
umask 077
git clone https://github.com/debuggin/tabula.git
COMMIT=$(git -C tabula rev-parse origin/main)
TABULA_REMOTE=$PWD/tabula sh tabula/deploy/build.sh "$COMMIT"
TABULA=tabula:$(echo "$COMMIT" | cut -c1-12)
```

Read the [README](../README.md) and [deploy/README.md](../deploy/README.md) before you continue, because this guide
relies on them rather than repeating them. If the build stops with `is there already`, the image for that commit exists
and you can use it. Stay on this commit until the switchover is complete; if you have to move to a newer one, repeat the
trial. Keep the assignments in a file that you can source in a new shell.

Now check that the names and ports are free:

```sh
docker ps -a --format '{{.Names}} {{.Ports}}' | grep '^tabula'
docker volume ls -q | grep '^tabula-'
for p in 8769 18769; do
  python3 -c 'import socket, sys; socket.socket().bind(("127.0.0.1", int(sys.argv[1])))' $p 2>/dev/null ||
    echo "port $p is taken"
done
```

No output means that they are. If Tabula is already in use here, also read [Add a project to a store that is already in
use](#add-a-project-to-a-store-that-is-already-in-use). If something else has taken a port, leave it alone;
[deploy/README.md](../deploy/README.md) says where to change Tabula's.

## Before you start

**Back up the old store.** Export everything the old tool can give you, including deleted and replaced notes and their
times, and copy its raw data files as well. Keep the backup in a private directory that agents don't search, record
checksums, and then prove that it is usable: open the copies, count the records, and compare the counts with what the
old tool reports. Keep this backup after the migration too, because the old IDs can only be looked up there.

```sh
(cd <backup directory> && sha256sum <files> > sums.txt && sha256sum -c sums.txt)
```

On a Mac without `sha256sum`, `shasum -a 256` does the same.

**Convert it to one plain form.** Write every old memory, whatever its state, to a single file, `old.jsonl`, one JSON
object per line. This one is wrapped only to make it easier to read:

```json
{"id": "n-17", "tool": "claude-mem", "project": "harbour", "title": "Ticket changes",
 "text": {"narrative": "...", "facts": ["..."]}, "state": "active", "links": ["n-52"], "tags": ["decision"],
 "created": "2024-05-02T08:11:00+00:00", "updated": "2024-05-09T10:00:00+00:00", "author": "agent-4",
 "from": "observations row 17", "rest": {}}
```

- `id` must be unique in the whole file. Where a tool numbers its records separately for each project, put the project
  in front: `harbour/3`.
- `project` is the old tool's own label. Don't correct it here.
- `text` keeps each of the old fields under its old name, word for word, and `state` keeps its old value.
- `created` and `updated` are in UTC. If the tool didn't record a date, use null.
- `from` says where the record came from, so that you can look it up again.
- `rest` takes everything that has no place above, because you can't know yet what will turn out to matter.

This file is a faithful copy. All judgement comes afterwards, in the working files.

**Collect what the user actually said.** You will check most memories against the user's own words, which survive in
past conversations. Claude Code stores these in `~/.claude/projects/<project>/<conversation>.jsonl`, and Codex under
`~/.codex/sessions`; for other agents, look in their settings folder. Extract every message the user wrote into one
file, with an ID, a UTC timestamp, the project, the text, and the message it replies to; a bare "yes" means nothing
without the question. Exclude text that was injected by a tool and conversations that were started by another agent.
Include messages the user sent while an agent was busy and options they picked from a list, since these are stored in a
different format and are easy to miss. If the conversations no longer exist, note which memories rest only on an agent's
word, so that you can tell the user before the switchover.

**Find out who works here.** List every agent app on the machine, every account it is used with, and which of them the
user talks to directly. Tabula's installer connects Claude Code, Codex and Antigravity. Any other MCP client you connect
by hand, with the server's URL and the header `Authorization: Bearer <token>`. Only a main agent, the one a person talks
to, may change memories, as [Who is calling](../README.md#who-is-calling) explains. An unknown client can't be told
apart and counts as a main agent, so if it mustn't change memories, give it the read-only token.

While you work, agents that assist you write only to files, and a single program under your control loads the data.

**Plan the downtime and the way back.** Correcting memories doesn't interrupt anyone, but the switchover does: anything
written to the old store after your final export would be lost, so no agent may be working then. Until agents start
writing to Tabula, going back is simple, and for that reason the switchover only stops the old store and never deletes
it.

## Settle the projects first

Old stores often hold several projects under one roof, sorted by whichever folder an agent happened to be in. Untangle
them before you correct anything, because the project decides what a memory is checked against and who will see it.

1. List the user's projects from their repositories and messages, not from the labels in the old store. A repository is
   usually one project, and so is a set of repositories that always change together.
2. Give each project one short, lowercase name, and use exactly that name everywhere. `harbour` in one place and
   `harbour-app` in another are two projects. If the agents already use names for these projects in other tools, keep
   them.
3. Assign every record in `old.jsonl` to a project by reading what it is about. A label such as "common" means nothing
   until you have checked it.
4. Decide what is `global`. A global memory applies to every project the user has, including ones that have nothing to
   do with each other: how to commit, how to write reports, what never to do without asking. A fact about two of five
   projects isn't global; store it in the project that owns the subject.
5. If a project deviates from a global rule, keep both: the global memory states the rule, the project's memory states
   the exception, and a link connects them. Tabula then shows the exception beneath the rule.

Write down which folder belongs to which project; the agents' settings will need it.

## Working files

You will do all your editing in two JSON files and treat the old store and `old.jsonl` as read-only. Each contains an
array of records. `memories.json` has one for each memory to be created:

```json
{"name": "ticket-changed-once", "place": "harbour",
 "text": "A ferry ticket can be changed once, up to an hour before the boat leaves (the user, 2024-05-02: \"once is enough\").",
 "source": "the user, 2024-05-02, about the ticket page", "evidence": "m118", "made": "2024-05-02T08:11:00+00:00",
 "replaces": ["n-17", "n-52"], "links": ["tickets-by-phone"]}
```

- `name` identifies the record within these files only. It is never loaded.
- `place` is a project name, or `global`.
- `source` is required. It says where the statement comes from, in words that still mean something later: who said it
  and when, a file and commit, or a measurement. Describe an old record by its kind and date ("an agent's note of
  2024-05-09, origin unknown"), not by its ID or tool. Without a source, nobody can tell what to check a memory against.
- `evidence` holds the ID of the message or old record for whoever checks your work. It is never loaded.
- `made` is the creation time of the old record, or of the most recent one if several were merged. For a memory with no
  predecessor, use the time of its source, such as the message or commit, or, for something you established yourself,
  the time at which you did so. If only the day is known, use midnight UTC. If the old record has no date at all, use
  that of the message or commit it rests on, or else the date of the export, and say in `source` that the date is not
  the original.
- `replaces` lists the IDs of the old records it was made from, and `links` names related memories. Name each pair in
  one of the two; the other then counts as linked, too.

`left.json` accounts for every old record that isn't migrated: `{"old": "n-31", "why": "progress note, long out of
date", "source": "the note itself"}`.

Together, the two must account for everything: **every ID in `old.jsonl` appears exactly once, either in a `replaces`
list or in `left.json`.** The only exception is a record you split, whose ID appears in the `replaces` list of each
part.

Write a small validation program and run it after every round of edits. It should enforce this rule, list the split
records so that you can confirm each one, and report:

- duplicate names, and links to a name that doesn't exist;
- memories of more than 120 words, with identical text, without a source, or without any link;
- old IDs or names of the old tools in any text or source (if a tool's name is an everyday word, look at each case);
- quotations that don't appear in the user's messages (a corrected typo is fine, but look at each case);
- missing fields, and timestamps that don't match the format shown above;
- anything that looks like a password, key or token. Have the program read known secrets from the export at run time;
  hard-coding them would create another copy.

## Correcting memories

A memory tells an agent how to do things here, long after the work that taught it is finished. A good one is a single
rule or fact that somebody who has read nothing else understands, that says whose word it is, and that would change what
an agent does.

Review every memory, and check every statement in it against its source. Sampling isn't enough.

**Is it accurate?** Find the message behind each statement attributed to the user. Check the wording, the date and the
meaning, and read the question it answered. Dates are often off by a day when a time near midnight was recorded in local
time, so use UTC throughout. Watch for missing conditions in particular, because "no, unless..." tends to get recorded
as "no". Check statements about code or infrastructure against the current code or system.

**Who said it?** Agents tend to record their own conclusions as if they were the user's decisions, and after a while the
two are impossible to tell apart. Quote the user briefly, with the date, and label everything an agent added: "the
agent's interpretation: ...". Then the user can correct a wrong interpretation instead of being told that they said it.
If no message supports a statement, don't attribute it to the user. When the user merely approved a proposal, say
exactly that: "the user agreed on 2024-05-02 to ...". Descriptions of how things work that only an agent ever wrote down
are worth keeping if someone's work depends on them, as long as the memory states their origin or says that it is
unknown.

**Is it still true?** Search later messages for the same subject, using several different phrasings. The user's most
recent decision wins: write the memory to reflect it, and list the superseded records in its `replaces`. Preserve any
part of the older decision that still applies. State only what holds now; Tabula keeps the history. If the user wants
something that the code doesn't do yet, write it as wanted, not as if it were there. If you can't tell which statement
is more recent, or whether both concern the same thing, ask the user.

**Will it still hold after this work is finished?** Two kinds of notes look like memories but aren't:

- *Something that holds only for now:* who is working on what, what is paused, an instruction for the job at hand. Every
  other agent that finds it will take it as meant for itself, so leave it out. An order the user has set for the work as
  a whole ("first the ticket sales, the timetable after the summer") is different: it guides everyone, so it is a
  memory, and says how long it holds.
- *A detail of one task:* its state, what was tried, the findings from one commit. If the task is still open, put the
  detail where the task is kept, and only then record it in `left.json`. If it also taught something lasting, that
  lesson is a memory.

**Does it cover a single topic?** A memory holds one rule or fact in about 120 words at most. Split anything broader
into separate memories and link them. When you do, restate the subject in every part. We learned this the hard way:
after we split our long memories, search results got worse, because sentences such as "It must never wait" no longer
said what "it" was. Open each memory by naming its subject in plain words, and state when it applies. If the old text
referred to another record by ID, spell out what it meant and add a link. Don't press memories into a template, though,
because texts that all look alike are hard to tell apart in a search.

**What belongs with it?** Link memories that somebody reading one would want to see too: parts of a split memory, a rule
and its exception, a decision and its reason. Do this for every memory while you have its subject in mind. It is easily
forgotten, and Tabula doesn't do it for you. A memory with no link at all should be one you have looked at and found to
stand alone.

**Where does it apply?** Check the project of every record once more, now that you know what it says. If the user's
messages don't settle the question, a rule about how agents behave is `global`, and anything about the product or its
code belongs to the project. Add the question to your list for the user.

**Is it a duplicate?** Merge memories that say the same thing into one that keeps the conditions of both, and list all
the old IDs in its `replaces`.

**Should it be migrated at all?** Besides what holds only for now, leave out the following, and record the reason in
`left.json`:

- progress notes, such as "finished X today, Y is next". If Y is still to be done and stands nowhere else, tell the
  user;
- instructions for using the old tool;
- what the code itself says at a glance;
- passwords, keys and tokens. Tell the user where you found one, without repeating it, and recommend changing it;
- anything else that wouldn't change what an agent does.

**Is anything missing?** Finally, read all the user's messages from beginning to end and ask of each one whether it
expresses a lasting rule or preference that no memory records yet. A rejected idea counts too, or some agent will
propose it again. If there is a list of finished tasks, read the closing comments as well, because lessons are often
mentioned only there.

## Dividing the review among several agents

One agent can review up to about a hundred records alone. Beyond that, divide the work if you can start other agents;
otherwise work through the batches yourself, one after another. Whatever the size, have the result checked by an agent
that didn't make the edits, or at least in a fresh session that has only the files.

Split the records into batches of 60 to 100, one file per reviewer. Keep each batch within one project, and keep records
about the same subject in the same batch. Otherwise two reviewers may each keep a copy of the same rule, or each may
drop theirs on the assumption that the other will keep it. Give each reviewer the batch, the user's messages, access to
the code and the relevant sections of this guide. Reviewers must record a decision for every record, including those
that need no change, and save their work often. They must not edit anyone else's batch; anything that affects another
batch goes into a notes file. Use a capable model, because this work depends on judgement.

Then have the second agent check every record against its source, starting with the ones that were left out. It should
correct mistakes, not style, and cite the message or line of code that proves each one. After a correction, repeat only
what it could have affected: have the changed records checked again, and run the validation on everything. Stop when a
check finds nothing that would mislead somebody.

Merge the batches yourself. Work through the reviewers' notes. Wherever a record was dropped because another one covers
it, confirm that the other one is still there. Look for duplicates across batches; the trial will help, because Tabula
reports similar memories as they are saved.

## Reviewing the whole

Reviewers see their own batch, and some mistakes are only visible from above. Before you load anything, let **one**
reader go through everything at once, with the authority to change it. It can be you.

1. Read all the memories on each subject together, once. Contradictory rules are often worded so differently that no
   similarity search pairs them up.
2. Read the global ones in a row and ask of each whether it holds in the user's most unrelated project.
3. Go through those without a link.
4. Collect the open questions, remove any that the messages already answer, and put the rest to the user all at once, in
   plain language. If nobody answers, proceed as the records say and keep the questions for the switchover.

Run the validation program again afterwards.

## Loading a trial store

Load the data through the server's own MCP tools, so that every memory passes the same checks as one written by an
agent. That takes a few seconds per memory, so run the load in the background, where no time limit can cut it off. If it
is interrupted all the same, start again with a new, empty volume.

`TV` names the Docker volume of the trial. Choose a new name each time, but keep the `-try-` in it, because the commands
that clear a trial away delete only volumes with that in their name:

```sh
TV=tabula-try-1
```

The next block starts a temporary server on whatever volume `TV` names, and creates it if it doesn't exist. You will use
the block again, unchanged, for every later trial and for the final load.

```sh
mkdir -p tokens
for t in full read; do [ -s tokens/$t.txt ] || openssl rand -hex 32 > tokens/$t.txt; done
docker run -d --name tabula-fill -p 127.0.0.1:18769:8767 -v "$TV":/data \
  -e TABULA_AUTH_TOKEN="$(cat tokens/full.txt)" -e TABULA_READ_ONLY_TOKEN="$(cat tokens/read.txt)" "$TABULA"
answers() { [ "$(curl -s -m 5 -o /dev/null -w '%{http_code}' http://127.0.0.1:18769/health)" = 200 ]; }
for n in $(seq 60); do answers && break; sleep 1; done
answers && docker inspect -f '{{.Name}} is up on {{range .Mounts}}{{.Name}}{{end}}' tabula-fill
```

The last command must print a line with the volume you chose. If it names another volume, the container of an earlier
trial is still running and the new one wasn't started: run `docker rm -f tabula-fill`, which leaves the volume alone,
and then the block again. If it prints nothing, check `docker logs tabula-fill`. Repeat the last three lines whenever
you restart the server, and put a time limit on every wait in your own scripts as well.

Each tool call is a single HTTP request to `http://127.0.0.1:18769/mcp`:

```python
import json, urllib.request

def call(url, token, tool, arguments):
    """Return the text of the response and whether the call was refused."""
    body = {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": arguments}}
    headers = {"Authorization": f"Bearer {token}", "Content-Type": "application/json",
               "Accept": "application/json, text/event-stream"}
    with urllib.request.urlopen(urllib.request.Request(url, json.dumps(body).encode(), headers), timeout=300) as answer:
        reply = json.load(answer)
    if "error" in reply:
        return reply["error"]["message"], True
    result = reply["result"]
    return result["content"][0]["text"], bool(result.get("isError"))
```

Work from the oldest memory to the newest:

1. Call `remember` with `text`, `source`, and either `project` or `"global": true`. Always give one of the two;
   otherwise Tabula may choose a project for you. If the call succeeds, the response starts with `saved t-xxxxx`, which
   is the new ID, even if it goes on to report a similar memory. Save the mapping from name to ID in `memory_ids.json`
   immediately.
2. Once all memories exist, call `link` with `id` and `to` once for each linked pair.

Log every response. If a call is refused, nothing was saved, and the response explains why, for example that the text is
too long or covers more than one topic. If a response contains `saved a duplicate` or `Very near it`, Tabula has found a
similar memory. Review each of these yourself, correct the files where necessary, and load everything again into a new
volume. Keep a list of the pairs you have found to be different, because the next trial will report them again.
Acceptance doesn't prove that a memory covers a single topic, because Tabula's check catches fewer than half of the
memories that cover several.

### Restore the original dates

Every memory now carries today's date, but agents need the original dates to weigh an old decision against a newer one.
No tool can set them, so this one step edits the database directly while the server is stopped. Have your loading
program write `tabula_dates.json`, an array with an entry `[new ID, made]` for each memory, with every time in the form
`2024-05-02T08:11:00+00:00`.

```sh
PYTHON=$(sed -n 's/^PY=//p' tabula/deploy/backup.sh)
docker stop tabula-fill
docker run -i --rm --network none -u 1000:1000 -v "$TV":/data "$PYTHON" python -c '
import json, sqlite3, sys
db = sqlite3.connect("/data/tabula.db")
with db:
    for id, made in json.load(sys.stdin):
        assert db.execute("UPDATE memories SET created_at = ? WHERE id = ?", (made, id)).rowcount == 1, id
print("memories:", db.execute("PRAGMA integrity_check").fetchone()[0])' < tabula_dates.json
docker start tabula-fill
```

The output must include `memories: ok`. Wait until the server responds again before you continue. Links keep today's
date, which is correct because that is when they were created.

## Verifying the result

Copy the database to a local SQLite file. The server can keep running while you do this.

```sh
docker run -i --rm --network none -u 1000:1000 -v "$TV":/data "$PYTHON" python -c '
import sqlite3, sys
store = sqlite3.connect("file:/data/tabula.db?mode=ro", uri=True)
copy = sqlite3.connect("/tmp/copy.db")
store.backup(copy)
copy.execute("PRAGMA journal_mode = DELETE")
copy.close()
sys.stdout.buffer.write(open("/tmp/copy.db", "rb").read())' > tabula.db
```

There are four checks, and each finds what the others can't: nothing was lost, the store has a healthy shape, the
memories are true, and an agent can work with them.

### Compare the store with your files

Write a separate program that compares this copy with your working files. Don't reuse code from the loading program, or
the comparison will share its bugs. These are the relevant tables:

| Table | Contents |
|---|---|
| `memories` | `n`, `id`, `project` (null for global memories, otherwise `n` in `projects`), `text`, `source`, `created_at`, `gone_at` (set when a memory is replaced or forgotten, so null for every memory you loaded) |
| `projects` | `n`, `name` |
| `links` | `a` and `b`, each an `n` in `memories`. Each pair is stored once, and the table has no `rowid` |

Compare in both directions, so that you find missing memories as well as unexpected ones, and cover texts, projects,
sources, links and dates. Also check that no old IDs or names of old tools remain in the store.

Then test the comparison itself. In a scratch copy of the database, change a letter in a text and one in a source,
delete a link and shift a date by a day, and confirm that the program reports all four. A comparison that has only ever
reported success may not be checking anything.

### Take the measurements

Save this program as `measure.py` and run it with `python3 measure.py` in the directory that contains `tabula.db`. It
only reads the file.

```python
import re, sqlite3, statistics
db = sqlite3.connect("file:tabula.db?mode=ro", uri=True)
share = lambda part, whole: f"{part} of {whole} ({100 * part / max(whole, 1):.0f}%)"

rows = db.execute("SELECT n, project, text, source FROM memories WHERE gone_at IS NULL").fetchall()
living, lengths = {r[0] for r in rows}, [len(r[2].split()) for r in rows]
linked = {n for a, b in db.execute("SELECT a, b FROM links") if {a, b} <= living for n in (a, b)}
print("memories:", len(rows))
print("length in words: median", round(statistics.median(lengths or [0])), "longest", max(lengths, default=0))
print("global:", share(sum(r[1] is None for r in rows), len(rows)))
print("with a source:", share(sum(bool(r[3]) for r in rows), len(rows)))
print("naming the user, then a date:", share(sum(bool(re.search(r"the user.*\d{4}-\d\d-\d\d", r[2], re.S | re.I)) for r in rows), len(rows)))
print("without any link:", share(len(living - linked), len(rows)))
```

The numbers below are from our own store of about 1,600 memories, taken the day we had finished putting it right. Where
a number says something about quality, treat ours as the least you should reach.

| Measurement | Ours | What to look for |
|---|---|---|
| Length | median 76 words | A median near 120 words suggests that memories still cover several topics; a very low one, that conditions were cut |
| Global | 29% | There is no right share; it depends on how alike the projects are. Zero is right for a single project whose memories are all about its product; otherwise it means that nobody asked the question. If it is more than half, read them again |
| With a source | 2%, a mistake we still have to repair | All of them |
| Naming the user and, after that, a date | 75% | Similar, if the user's messages survive, because a quotation is usually introduced that way. The others have to name an agent, the code or a measurement as their origin |
| Without any link | 3%, and rising, because nobody links the new ones | Only those you have looked at and found to stand alone |

Percentages mean little below about thirty memories. And a measurement is a reason to look, never a goal: linking
memories at random would improve the last number and nothing else. When a number looks wrong, read the memories behind
it and correct what is wrong with them. If nothing is, leave the number alone.

### Read a sample

Now have somebody who didn't do the work, a fresh agent or the user, read 20 memories picked at random by a program, or
all of them if there are fewer. Give them the user's messages and the code. Is each one true, does it name its subject
and its origin, does it cover one topic, is it in the right project? Of 20 of ours, all named their subject, 17 named
their origin, and 2 covered more than one topic.

A fault in the sample is rarely alone. Work out what let it through, search all the memories for the same thing, and
correct every one.

### Use the store as an agent would

The store can match your files exactly and still be of little use in practice, so try it out with the read-only token in
`tokens/read.txt`:

- **Ask it.** Pick ten memories at random and have someone write a question for each, in everyday words that don't
  appear in the memory, the way an agent would ask in the middle of its work. Put them to `recall`. In our store of
  1,600, six of the ten were among the first three results. In a smaller store, expect more. Where the right memory is
  missing, it often doesn't name its subject.
- **Ask a fresh agent about the past.** Give it read-only access to the trial store and no other context. What did the
  user decide about a subject on which they changed their mind? Which idea did they reject? Which rule applies in one
  project but not in another? Only a good store can answer these, and the answer should name the date and whose word it
  is.

Correct mistakes in the working files, never in the store. Then discard the trial and load everything again under a new
volume name. Repeat this until only questions for the user remain. A fresh agent has to try the store again only if you
changed more than the wording of a few memories.

```sh
docker rm -f tabula-fill
case $TV in *-try-*) docker volume rm "$TV" ;; *) echo "$TV kept: it isn't a trial's volume" ;; esac
```

If you aren't permitted to delete containers, stop it and rename it with `docker rename` instead. The next trial uses a
new volume in any case.

### Add a project to a store that is already in use

If Tabula already serves another project on this machine, load your memories into a copy of the existing store. Back it
up with `backup.sh`, set `TV` to a new name, restore the backup into it, and then start the trial server with the block
above:

```sh
TV=tabula-try-1
TABULA_BACKUP_FOLDER=<folder> sh tabula/deploy/restore.sh folder tabula-<UTC> "$TV"
```

The rest of the procedure is the same, with two differences: confirm that all existing memories are unchanged, and pay
special attention to similar global memories, because the user may have stated the same rule in both projects.

## Preparing the agents' configuration

The new store won't help an agent whose instructions still point to the old one. Before the switchover, find every file
that agents load automatically: instruction files such as `CLAUDE.md`, `AGENTS.md` and `GEMINI.md`, rules, skills,
commands, hooks, settings, `.mcp.json`, and the memory directories that some agents keep themselves. Include files that
these refer to, scripts that launch agents, Git hooks and scheduled jobs. Search the actual directories instead of
relying on a list.

```sh
grep -rnoIiE --exclude-dir=.git --exclude-dir=jobs --exclude-dir=brain --exclude-dir=.tmp --exclude='*.jsonl' \
  '<old tool>|<pattern of the old ids>' <project> ~/.claude* ~/.codex ~/.gemini
find <project> ~/.claude* ~/.codex ~/.gemini -iname '*<old tool>*' -not -path '*/.git/*'
```

Name the folder of every project, and add the settings folders of any other agents you use. The first command prints
only the matching words, not whole lines, because settings files may contain tokens. It skips logs of past sessions,
which agents don't load. The second finds files that are named after the old tool.

Prepare the new version of each file in your working directory, next to a copy of the original, and list the files to be
deleted. For each file:

- Treat rules and facts in instruction files like any other memory: check them, move them to Tabula, and remove them
  from the file, including things like the command that runs the tests. Two copies will eventually disagree.
- Remove the blocks that old tools have written into `CLAUDE.md` and `AGENTS.md` themselves, often between a pair of
  HTML comments, along with their skills.
- Add one line saying that memories are in Tabula. Remove instructions such as "always search the memory first"; the
  server tells agents when to use it.
- Remove permissions, deny rules and hooks that belong to the old tool. Delete a hook script only after nothing refers
  to it any more, and delete a settings or instruction file if nothing is left in it.
- If an agent keeps a memory of its own, such as Claude Code's auto memory, its contents have been through the review
  like everything else. Delete those files, including the index, or they will compete with Tabula, and ask the user
  whether to turn the feature off.

**Set the project of every folder.** Use the list you made at the beginning. Without it, Tabula may file a new memory
under the wrong project.

- *Claude Code:* in the folder's `.mcp.json`, add a complete entry for the server, with its URL, token and `Project`
  header, as [Projects](../README.md#projects) shows.
- *Codex:* in the folder's `.codex/config.toml`, add only the header. Codex reads this file only in projects it has been
  told to trust.

  ```toml
  [mcp_servers.tabula.http_headers]
  Project = "harbour"
  ```

- *Antigravity* has no such file, so agents name the project in each call of `remember`. For any other client, set the
  `Project` header if it can do that for a single folder. Otherwise, put the project's name in the folder's instruction
  file.

The permanent token doesn't exist until the switchover, so leave a placeholder for it. If `.mcp.json` is, or could end
up, under version control, write `Bearer ${TABULA_TOKEN}` instead of ever storing the token in it. Claude Code expands
this from the environment it was started in, so the variable must be set there before the first new session.

If a Claude Code account must not change memories at all, deny it `mcp__tabula__remember`, `mcp__tabula__change`,
`mcp__tabula__forget` and `mcp__tabula__link` in its settings before you install the server.

## Switching over

Before you begin, show the user the questions you raised and how each was resolved, what was left out and why, the
measurements and the results of the sample, which configuration files will change, how long agents will be unable to
work, and how to roll back. Tell them, too, that the installer adds a hook that sends what they write, and the end of
the agent's message before it, to a Claude model on their own account, to notice decisions that weren't saved;
[deploy/README.md](../deploy/README.md) has the details. If the old tool still holds tasks, say what happens to them.
Wait for their approval.

Follow these steps in order, and check the result of each one before you continue. If something goes wrong, roll back
rather than improvising a fix halfway through.

1. **Stop all work.** You must be the only agent running, and no scheduled job may write to the old store.
2. **Make the final backup.** Export the old store again, and verify the export as you did the first one. Compare it
   with the export you worked from, review anything added or changed since then, and update your working files. Expect
   to find something. This backup is the one that stays, so its folder must be as private as your working directory.
3. **Stop the old server** and its scheduled jobs, unless it still [holds tasks](#if-the-old-tool-holds-tasks-as-well).
   Don't delete it.
4. **Load the final data.** Remove the last trial's container with `docker rm -f tabula-fill`, and choose the permanent
   volume:

   ```sh
   TV=tabula-data
   docker volume ls -q | grep -xF "$TV"
   ```

   The second command must print nothing: you load into a new volume only. If Tabula is already in use, or an earlier
   attempt took the name, choose another, such as `tabula-data-2`. For a store that is already in use, make a backup now
   and restore it into this volume. Then start the temporary server on it, load the data, and repeat the dates, the
   comparison and the measurements. If something goes wrong here, start this step again under another name, and don't
   delete anything.
5. **Start the permanent server** on this volume. Create its tokens as the [README](../README.md#start-it) describes. If
   Tabula was already running, keep its tokens, and first put its container aside. It keeps its image and its volume, so
   you can roll back to it, and the file tells you which they were:

   ```sh
   docker inspect -f '{{.Name}} {{.Config.Image}} {{range .Mounts}}{{.Name}}{{end}}' tabula | tee server-before.txt
   docker stop tabula
   docker rename tabula tabula-before
   ```

   Then, in either case:

   ```sh
   docker rm -f tabula-fill
   docker volume inspect -f '{{.Name}}' "$TV" &&
     TABULA_CREDENTIALS=<folder> sh tabula/deploy/run_live.sh "$TABULA" "$TV"
   docker inspect -f '{{.Name}} is on {{range .Mounts}}{{.Name}}{{end}}' tabula
   ```

   The last command must name the volume you have just loaded. If the name were wrong and nothing checked it, the script
   would start on a new, empty volume without a word.
6. **Update the agents' configuration.** Save the original files, put the prepared ones in place, fill in the token
   placeholders, and run the installer on the system where the agents run. The last argument is optional: it names an
   old MCP server whose entries should be removed. Leave it out if agents still need that server for anything else.

   ```sh
   TABULA_CREDENTIALS=<folder> sh tabula/deploy/install.sh show <old memory server>
   ```

   `show` only prints the planned changes. Review them, then run the command again with `put` instead of `show`. The
   installer then asks each agent to call the server, and every one must report `answered`. Connect any other MCP client
   by hand. If you use Codex, open `/hooks` in it, look at the new hooks and trust them; it doesn't run them before
   that.
7. **Start a new session.** If `.mcp.json` refers to `TABULA_TOKEN`, set it first. Running agents, including you, still
   have the old tools loaded, so write down the remaining steps, and ask the user to close your session and point a new
   one to them. In the new session, save a test memory, find it with `recall`, and remove it with `forget`. Do this in
   one folder of each project.
8. **Check for leftovers.** Repeat the search from the previous section until it finds only historical records. Before
   it first changes a settings file, the installer saves a copy named `<file>.before-tabula`. The copy of a project's
   `.mcp.json` is in `~/.claude`, with the project's path in its name. These copies may contain tokens and the old
   tool's entries. `install.sh out` deletes them, but `put` leaves them there, so delete them yourself, one by one
   rather than with a wildcard, once everything works.

To roll back before agents have written to Tabula, run `install.sh out`, restore the original configuration files, stop
the new server with `docker stop tabula`, and start the old one and its scheduled jobs. The `out` command removes the
new entries but doesn't restore the old ones, so you need your own copies. If Tabula was running before the migration,
start its old container again:

```sh
docker rename tabula tabula-new
docker rename tabula-before tabula
docker start tabula
```

Once agents have written to Tabula, you will also have to carry their work back by hand. To find all of it, copy the
database again as described in [Verifying the result](#verifying-the-result) and run your comparison program: whatever
now differs from your files was written since. Don't rely on `list` for this. It shows new memories first, but not
changes to older ones.

## After the switchover

**Back up regularly.** [Back up](../deploy/README.md#back-up) explains how to run a daily backup from its own copy of
the scripts, so that it no longer needs your clone. Run it once by hand and look for `OK` in `backup.log`, and check the
next day that it also ran on schedule.

**Keep the memories true.** What you have built starts to decay as soon as people use it, and most of that can be
prevented by one habit: a memory changes at the same moment as the thing it describes. When the user decides something
new, change the memory that says otherwise instead of adding one that contradicts it. A new memory gets its source and
its links straight away. In our case, 18 of the 22 memories saved in the first hours after the switchover had no links.
After about a week, take the measurements again, and look at what has changed since the migration.

**Clean up last.** Leave the old server stopped until you have seen a scheduled backup succeed. Then give the user a
list of everything that remains of the old system, including containers, volumes, programs and directories, and delete
only what they approve. A tool's folder in the home directory often holds the data of every project, also of those you
haven't migrated, and one that holds tasks as well stays until these have moved. Then delete your own working copies:
`old.jsonl`, the copies of old databases, the collected messages and the trial tokens. They contain every secret the old
store did. Keep the final backup even after everything else is gone. It replaces the first one, and only the user can
decide to delete it.

## Getting the data out of the old tools

Tools change quickly. Each section says whether we ran the commands on data made with the tool itself, in December 2026,
and with which version, or only read about them. If yours is a different version, look before you trust a field name.

### Any tool, known or not

1. **Find the data.** Look at the tool's configuration, its entry in the agents' MCP settings, its Docker volumes, a
   hidden folder in the project or home directory, and its documentation. Check how many stores there are: many tools
   keep one per project, per user, per branch or per account, and it's easy to export only the current one.
2. **Copy it before you open it.** Stop the tool or use its own backup command, then work on the copy. A SQLite database
   that is in use consists of up to three files, and copying only the first loses the latest changes. This takes a
   consistent copy without changing the original:

   ```sh
   python3 -c '
   import sqlite3, sys
   old = sqlite3.connect(f"file:{sys.argv[1]}?mode=ro", uri=True)
   new = sqlite3.connect(sys.argv[2])
   old.backup(new)
   for name, in new.execute("SELECT name FROM sqlite_master WHERE type = ?", ("table",)).fetchall():
       print(name, new.execute(f"SELECT count(*) FROM \"{name}\"").fetchone()[0])' <old database> <copy>
   ```

3. **Prefer the tool's own export, but don't trust it to be complete.** Exports often leave out deleted records, or
   everything past the first page. Compare the number of records with the raw data.
4. **Learn what each field means** from the records themselves. Write down, for every column, what it holds, with an
   example. Names mislead: `updated` may be the time of the last search, and `source` may be the name of a program. Look
   for dates in seconds, milliseconds and local time.
5. **Write a small converter** for `old.jsonl` and count the records in the raw data and in the file, by type and state.
   The numbers must match, or you must be able to say why they don't.
6. **Read ten records of each type next to the original.**

Some things have no counterpart in Tabula:

| In the old tool | What to do with it |
|---|---|
| Tags, labels, categories | Use them to sort records into projects; if a tag says something the text doesn't, add it to the text |
| Scores, importance, access counts, decay, embeddings | Leave them out. They describe the old search, not the content |
| Typed links ("supersedes", "contradicts") | Tabula's links have no type. Act on "supersedes" by merging the records, and spell out anything else in the text |
| Attachments and pictures | Put them where the project keeps its files, and name the path in the text |
| Automatic summaries of sessions | Mostly progress notes. Search them for decisions and lessons, and check each against what the user said |

### Plain Markdown files

They need no export. Treat each heading or bullet that states something about the project or the user's wishes as one
record, with an ID made from the file and a number, such as `CLAUDE.md/3`. Instructions for using an old tool, and
blocks that a tool wrote itself, are not records; you will remove them when you prepare the agents' configuration. The
file's modification time is rarely the date of a statement; if the file is under version control, `git log -L <first
line>,<last line>:<file>` or `git blame`, run in that repository, shows when a line was written. Look for `docs/`,
`notes/`, `memory-bank/`, `.cursor/rules/` and decision records as well as the instruction files.

### What the agents keep themselves

| Agent | Instructions | What it writes by itself |
|---|---|---|
| Claude Code | `CLAUDE.md`, `CLAUDE.local.md`, `.claude/CLAUDE.md` and `.claude/rules/` in the project and the folders above it, the same in `~/.claude`, and sometimes `AGENTS.md` | `~/.claude/projects/<project>/memory/`: `MEMORY.md`, an index, and one Markdown file per subject. The setting `autoMemoryDirectory` can move it |
| Codex | `AGENTS.md` and `AGENTS.override.md` in `~/.codex` and in each folder from the repository root down | `~/.codex/memories/` or, in newer installations, `~/.codex/memories_v2/`; after an update both may be in use |
| Antigravity | `AGENTS.md`, `GEMINI.md` and `.agents/` in the project, `~/.gemini/GEMINI.md`, `~/.gemini/AGENTS.md`, `~/.gemini/config/` | conversations and their documents in `brain/` below `~/.gemini/antigravity` or `~/.gemini/antigravity-cli`, and in some versions a `knowledge/` folder beside it |

*Read in the vendors' documentation, except for Antigravity's own folders: `brain/` we saw on a machine, `knowledge/` is
described only by third parties.* With several accounts there are several such home folders (`CLAUDE_CONFIG_DIR`,
`CODEX_HOME`). Everything in the last column was written by an agent, even where it reads like a rule from the user. In
Claude Code's index, a line often says more or less than the file it points to, so read both.

### claude-mem

*Version 18.2.0. We created records with the program's own database code and read them with SQLite.*

The database is `~/.claude-mem/claude-mem.db`; copy it as shown above. Of its many tables, these matter:

| Table | Becomes |
|---|---|
| `observations` | One record each: `title`, `subtitle`, `narrative`, `facts` and `text` go into `text`, `type` and `concepts` into `tags`, `project` and `created_at` as they are |
| `session_summaries` | One record each, mostly to be left out. `learned` and `notes` sometimes contain a lesson. `next_steps` sometimes names work that nobody wrote down anywhere else; give the user a list of what is still to be done |
| `user_prompts` | Not records at all, but the user's own words with a date. Add them to the messages you collected; join `sdk_sessions`, whose `id` is `session_db_id`, for the project |

`facts`, `concepts`, `files_read` and `files_modified` are JSON arrays stored as text. Where `merged_into_project` is
set, that is the project the record counts towards. All observations were written by a model that watched the session,
none by the user. There can be thousands, most of them about what was done rather than what holds, so expect to keep a
few in a hundred. The program updates itself and has a background worker: stop it before the final export.

### Mem0

*Version 2.2.1 of the Python package, run with a local Qdrant store.*

For the self-hosted version, export with the configuration your application uses:

```python
import json
from mem0 import Memory

memory = Memory.from_config(CONFIG)  # the same configuration as in your application
with open("mem0.jsonl", "w", encoding="utf-8") as out:
    for scope in SCOPES:  # for example [{"user_id": "ann"}, {"agent_id": "bot"}]
        for record in memory.get_all(filters=scope, top_k=1000000)["results"]:
            out.write(json.dumps(record | {"history": memory.history(record["id"])}, default=str) + "\n")
```

Two things go wrong easily. `get_all` returns only 20 records unless you raise `top_k`, and it refuses to run without a
user, agent or run to filter by, so you need the complete list of those first. Get it from your application or from the
payloads in the vector store, and compare the total with the number of points there. `memory` becomes the text,
`metadata` goes into `rest`, and the user or agent it belongs to usually tells you the project. The history shows
earlier wordings. Unless a record was added with `infer=False`, its text is a model's summary of a conversation, not
what anybody said.

The hosted service offers `get_all` and `create_memory_export` in its client. *We only confirmed that these methods
exist.*

### Basic Memory

*Version 1.1.0, run.*

The notes are Markdown files, by default in `~/basic-memory`; `basic-memory project list --json` shows every project and
its folder. The database in `~/.basic-memory` is only an index and can be ignored. The front matter holds `title`,
`type` and `permalink`, but no date, so use the file's history. A line such as `- [rule] ... #tickets` is an observation
with a category and tags, and usually one record. A line such as `- needs [[Payment]]` is a link to another note; keep
it in `links`. A project can also live in the service's cloud, where the list shows it with a cloud path.

### The MCP reference server (`server-memory`)

*Version 2.2.4, run.*

It keeps one JSONL file, at the path in `MEMORY_FILE_PATH`, or `memory.jsonl` in the package's own folder, where an
update or a cleared `npx` cache can delete it. Make your backup early.

```json
{"type":"entity","name":"tickets","entityType":"topic","observations":["Never sold for a cancelled boat","Changed once"]}
{"type":"relation","from":"tickets","to":"payment","relationType":"needs"}
```

Each observation is a record of its own. It rarely names its subject, because the entity did that, so keep the entity's
name with it: `tickets: Never sold for a cancelled boat`. There are no dates, no authors and no IDs; make IDs from the
entity's name and a number.

### Serena

*Version 2.1.0, run.*

Memories are Markdown files in `.serena/memories/` in each project, possibly in subfolders, and in
`~/.serena/memories/global/` for all projects. They have no metadata. Many were written by an agent when it first
explored the project and describe its structure or its commands; the code says that better, so keep only what can't be
seen there. Serena also searches and edits code. If your agents use it for that, only its memories go, and the server
stays.

### Beads

*Version 1.5.0, run.*

Beads is a task tool that keeps memories next to its issues. In the folder that contains `.beads`:

```sh
bd export --all -o <working directory>/beads.jsonl
```

`--all` matters: without it, the export leaves the memories out and doesn't say so. They are the lines with
`"_type":"memory"`, with a `key` and a `value` and no date. A repository can have its own database in `.beads`, so look
in each.

The other lines are the issues. They are tasks, which [have to be kept](#if-the-old-tool-holds-tasks-as-well): keep them
in the backup, and leave Beads, its Git hooks and its block in `CLAUDE.md` and `AGENTS.md` in place. Do read the issues
for lessons, though. `close_reason` and `comments` often contain one that nobody saved as a memory.

### Graph databases (Graphiti, Zep, Cognee)

*Not run; from their documentation.* These extract entities and facts from text with a model and keep them in a graph
database. If the original texts are stored too, as Graphiti's episodes are, export those and work from them. Otherwise,
export each fact with the names at both ends and its dates, and treat it as an agent's conclusion. Facts that have been
marked as no longer valid are history: use them to see what changed, but don't migrate them.

### Notes in a map of the code

An index or a graph of the code is computed from the files, so there is nothing in it to migrate. Some of these tools
also keep what a person or an agent *wrote*, and that can be worth a memory:

| Tool | Where the written part is |
|---|---|
| Graphify 0.9.138 *(run)* | `graphify-out/memory/*.md`: saved questions and answers with an `outcome`. `graphify-out/reflections/LESSONS.md` is generated from them, so don't count it twice |
| codebase-memory-mcp 0.13.0 *(run)* | One architecture document per project: `codebase-memory-mcp cli manage_adr --project <name> --mode get`. Deleting the project from the index deletes it too |

Notes about code go out of date faster than anything else, so check each against the code as it is today. An answer that
an agent saved ("`price` is called only by `sell`") was true on the day it was written, and agents can look it up in the
code. A reason ("we don't call it from the import, because prices are already rounded there") can't be looked up, and is
worth a memory if it is still true.
