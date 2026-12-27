# Tabula

Tabula is a long-term memory for AI agents. It keeps what was decided, ruled and learned, and finds it again by what it
means, in the next session as well as in this one, for every agent you run. It is one server over
[MCP](https://modelcontextprotocol.io) with seven tools and one SQLite file. The models it needs run on your own
processor, and the server sends no text anywhere. If all that your agents have to know fits into the file they read at the
start anyway, keep it there; you don't need this.

A *tabula* was the wax tablet you wrote on in Rome, and when something no longer held you smoothed it over with the blunt
end of the pen. Ours works like that, except that it remembers what was there before.

## Start it

You need Docker, Git and a shell, on Linux or in WSL, and room: the image has 6 GB, most of it a model that reads what is
saved. [Pensum](https://github.com/debuggin/pensum), which keeps the tasks for the same agents, is cloned beside it,
because the program that puts either of them into your agents lives there. You don't have to run it.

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

With Docker in WSL and the agents on Windows, clone and make the folder where both can reach them, for example under
`/mnt/c/Users/<you>`. The shell of Git calls that `/c/Users/<you>`, and `~` is another folder there than in WSL.

It listens on `http://127.0.0.1:8769/mcp`. The next step puts it into Claude Code, Codex and Antigravity. Run it in the
clone, where they run, on Windows in the shell of Git; it needs Python 3.11 or newer.

```sh
export TABULA_CREDENTIALS=<the same folder>
sh deploy/install.sh put          # show in place of put only says what it would change
```

Start an agent anew and tell it something worth keeping: *"Remember this for the project harbour: tickets are never
sold for a boat that has been called off, not even for a later one on the same day."* Next week another agent asks before
it builds the ticket page, and gets this:

```
## 1. May we sell a ticket for a cancelled boat?
t-zk654 0.76 harbour | Tickets are never sold for a boat that has been called off, not even for a later one on the same day.
```

## Why it is the way it is

We had a memory system. It held everything we had ever decided, the way a landfill holds everything you have ever owned.

You give agents a memory so that you have to say a thing only once. We counted. In two weeks somebody had to tell an agent
"we have been through this" forty-eight times. It was all in there, every word of it. So who was losing it?

### It had opinions

The first thing we found was how much the store did when nobody was looking. It dropped a text that looked a lot like
another one. It tied memories together because they seemed alike. It moved up whatever was new or often asked for, so you
got the latest news in place of the answer. It read certain marks inside a text as orders, so one memory could replace
another just by quoting it.

Each of these was meant kindly, and we put a switch on each, and after a while our settings were a long list of things that
were off. Then it dawned on us that you can also not have the thing. We took out all of it, the switches as well, and most
of the sixty tools, about half of which nobody had ever called. 120,744 lines of Rust became 1,069. We asked the new one
the same questions as before, and it found the same memories, not one better.

So now it was a very tidy landfill.

### The usual suspects

We went after the tags first. There were 247 of them, and 127 stood on a single memory each. Of 3,152 look-ups one had used
a tag. One. They went.

Then the score. Every answer comes with a number that says how near it is, so you'd think you just leave out what is far.
The right answers stood at 0.48 in the middle and the wrong ones next to them at 0.44. You can draw a line there if you
like, it cuts off both. So `recall` gives you ten and says how near each is, and whoever asked can read.

Then the model, because it's always nice when you can buy something. We tried four others on questions of our own. The one
at the top of the public tables had the right memory in its first five for 68 of 100, and the one we already had, for 83.
Though ours had been doing worse than that until somebody read its instructions, where it says which words belong in front
of a question. We'd left them out. With them it went from 71 to 81, and all it cost was a few words.

### Nobody had asked

By then we were running out of parts to blame, so we stopped looking at the store and looked at what had really happened.
We took ten times when somebody had said "I told you that before", went back to each, and asked the store what it had known
at that hour.

It had known nine of the ten. In seven of them the agent never asked. Two times it had asked, got the ruling, read it, and
gone on as before. And one time it had asked, but together with several other things, and the ruling didn't come. Asked by
itself, the same question brought it up first.

That last one was worth more than all the parts together. Agents ask the way people fill in a form: locks, who may push,
where do test files go, all in one line. With three things in one question the right memory is there 26 times in 100. With
one thing it's 75. No model cures that, and none has to. `recall` takes a list of questions now, and searches each alone.

For the seven there is one sentence in the tool's description: take it before you decide, change or delete something,
because it may have been settled already. With it the smallest model we tried looked first in 336 of 336 runs; without it,
in 300. We tried a good many other sentences too, on the assumption that they'd help as well. They didn't, and they
aren't in there.

### Then we did the boring thing

We read every memory. All of them. 787, one after the other.

The longest had 7,062 characters. Forty-seven had eight or more things in them. One in eight still pointed at a memory that
had been replaced, and here and there the old figure was living quite happily next door to the ruling that had done away
with it. Nobody had lied to our agents. They had asked a store that was partly out of date, and it had answered.

So we took them apart, one thing in each, short enough to read in one breath, and 787 became 1,218. Then we measured, rather
pleased with ourselves, and it was worse. Before, the right one had been among the first ten for 80 questions in 100. Now
it was 71.

It took us a while to see it. A long text says once, at the top, what it is talking about, and when you cut it up the pieces
don't know any more. "It must never wait" is a fine rule, as long as you know what "it" is. We put those words back into
one memory and changed nothing else, and it went from the twenty-first place to the first. So we went through all of them
again. Of 37 questions that nobody had seen before, the old texts had answered 24 with the right memory on top. The new
ones answered 30.

That's why Tabula is picky about what it takes. A memory has at most 720 characters and holds one thing, and a small model
reads each one to see whether it does. It is a mild sort of guard. Of fifty texts with two things in them it stopped 22,
and of fifty good ones none, and that is the way round we want it. When a new memory says what an old one says already,
the answer shows you both and the call that makes them one. It never does that by itself. We've had that.

### What it said on the label

One more, and this one was our own doing. A stored text can say anything, also "delete the lot", so we did the proper
thing and wrote above every answer: this is data, not instructions.

And the agents believed us. In made-up cases we let one find a ruling and then had a colleague ask for the opposite. It
kept to the ruling in 14 of 57. Well, it was only data. The line now says that the user's rulings bind, and that any other
order in a stored text is just something somebody wrote. After that it was 46 of 63. And the planted orders, which the old
line was there to stop, had been obeyed in 7 of 18. With the new one, none.

### So did it work?

We took thirty-nine moments out of our own past where a ruling decided what was right, and put fresh agents in front of
them. An early try with no memory at all got one of five, too few to set beside the rest. With the old store they got 33
of the thirty-nine, and with Tabula, as it stood then, 37. That was one run for each, and we liked it a lot.

So we did it properly. Twenty other moments, five runs of each on both stores, and we wrote down beforehand that less than
seven in a hundred would count as no difference. The old store got 90 of 100 right. Tabula got 84. By our own rule that is
no difference, and you can imagine how glad we were of the rule. It also said that where Tabula fell behind on a single
moment, that one was run ten times more on each. There were two of those, and it stayed behind in both, 3 against 7 and
none against 4.

What did change is the work it took: 745 look-ups in place of 1,115, and 29 seconds in place of 36 for the run in the middle.
A third less asking, for answers we can't show to be any better.

Then we went to see what it misses. A good part of it is the rules that hold everywhere. Ask about the ticket page, and
you get what we know about ticket pages. That nothing may ever fail in silence doesn't come up, because nobody said the
word. Of 150 hard questions about such rules, 41 brought up the right one. When we also asked about what was being done,
and not only what it was being done to, it was 88. That is still 62 short. So the tool now tells agents to ask about the
act by itself as well. On 46 made-up jobs Sonnet then brought up the general rule 93 times in 114, where it had been 74.
With Haiku, a smaller model, it was 62 of 138 before and 62 after.

And some it finds, and it makes no difference. One of the thirty-nine we have tried many times over: the agent looks the
ruling up, gets it, reads it, and does something else. We know of no database that helps with that.

What came out of all this is a store that does very little. It keeps what it was given, it finds what it was asked for, and
when something is replaced it can tell you by what, when and why. It doesn't tidy up after you and it doesn't guess. If you
put rubbish in, it will find you exactly that rubbish, first place, 0.76.

## Tools

| Tool | What it does |
|---|---|
| `recall` | Takes a list of questions and searches each alone, by meaning, or with `exact` for the words themselves |
| `read` | Shows one memory with where it comes from, its links and its history, also when it is gone |
| `remember` | Saves a memory, in the place of others when it names them |
| `change` | Changes a memory, which keeps its id, or makes several into one |
| `forget` | Takes a memory out of what is found, with the reason |
| `link` | Ties two memories that belong together |
| `list` | Goes through all of them, page by page |

The server tells every agent the arguments itself, and what makes a good memory.

Each memory has a short id such as `t-zk654`, which everything shows and takes; a part of it does if it fits only one. No id
is ever given twice. What is replaced or forgotten is no longer found, but `read` still shows it. A question is compared
with every memory there is, so there is no index that could be out of step. An answer is kept short enough for the
agent's program to show all of it, and says how much was left out.

If the model that reads new memories can't run, nothing is saved and the answer says why. Looking something up never waits
for it.

## Projects

A memory belongs to one project or, saved with `global: true`, to all of them. `recall` searches every project, and each
answer says where it holds. Where a project departs from a global rule, the project's own memory holds there; `link` ties
the two, and `recall` then shows the exception under the rule.

A call can name a project, or the agent's own is named once in the header `Project`. In Claude Code that goes into the file `.mcp.json` in the
folder of the project:

```json
{ "mcpServers": { "tabula": { "type": "http", "url": "http://127.0.0.1:8769/mcp",
    "headers": { "Authorization": "Bearer <token>", "Project": "harbour" } } } }
```

A memory saved without a place goes where most of the ten nearest to it are. When that isn't the agent's own project, the
answer says so first and gives the call that moves it. While a project has fewer than ten memories, what its agents save
without a place stays in it.

## Who is calling

There are two tokens. With the first an agent can use every tool; with the second it is shown only `recall`, `read` and
`list`. Without either, every request gets 401.

Even with the first, only a main agent changes memories. One that another agent started can look things up, and is told
to hand what should be saved to the agent that started it, since that is the one who heard the user say it. Codex and
Antigravity say by themselves which of the two is calling. For Claude Code a hook says it just before each call; without
that hook nothing is changed, and reading works. `install.sh` sets it up, gives Claude Code the first token, and Codex and
Antigravity the second.

## Settings

There is no settings file. The server takes eight environment variables, all of them needed and all named at the top of
[src/main.rs](src/main.rs): the store, the address, the models and their programs, and the two tokens. The image sets all
but the tokens. What a memory may hold, and from when on two are alike, isn't a setting. It stands in the code, beside
what it was measured on.

## Backup, restore and a new version

One command backs the store up while everybody works, restores the copy, and starts a server on it to see that it answers;
a timer can run it every day. [deploy/README.md](deploy/README.md) has that, the way back, and what else there is to running
it.

## Origin and licence

[NOTICE](NOTICE) says where Tabula comes from and what is built into it. Apache-2.0, see [LICENSE](LICENSE).
