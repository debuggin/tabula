# Running Tabula

Tabula runs as a single container. The scripts in this folder build it, start it, connect it to your agents, and back it up.
They run on the Docker host, on Linux or in WSL, except for `install.sh`, which runs wherever the agents do. No container
mounts a host folder: scripts are streamed in and backups are streamed out.

| Script | What it does |
|---|---|
| `build.sh COMMIT` | Builds the image `tabula:<first 12 characters of the commit>` |
| `run_live.sh IMAGE [VOLUME]` | Starts the container `tabula` on `http://127.0.0.1:8769/mcp`, reachable only from this machine |
| `install.sh show\|put\|out\|ask` | Adds the server and its hooks to every agent on this machine, or removes them |
| `backup.sh` | Backs up the store while the server is running, verifies the backup, and keeps the ten newest |
| `restore.sh folder\|volume BACKUP VOLUME` | Restores a backup into a new volume |

The other files are used by these scripts, except for `systemd/`, which holds the timer for daily backups.

| Setting | Used by | What it is |
|---|---|---|
| `TABULA_CREDENTIALS` | `run_live.sh`, `install.sh` | The folder with `live-token-rw.txt`, the token for every tool, and `live-token-ro.txt`, the read-only token; keep it outside any repository |
| `TABULA_BACKUP_FOLDER` | `backup.sh`, `restore.sh` | An existing folder for the host's copies of the backups |
| `TABULA_BACKUP_SECOND` | `backup.sh` | Optional: a command to run after each backup |
| `TABULA_REMOTE` | `build.sh` | Another repository to fetch the commit from, such as the full path of a clone; the default is `https://github.com/debuggin/tabula.git` |

`run_live.sh` and `install.sh` need the same credentials folder. On Windows, note that `~` is one folder in WSL and another
in Git Bash, and that `/mnt/c/Users/<you>` in WSL is `/c/Users/<you>` in Git Bash.

`run_live.sh` hands the tokens to the container as environment variables, so anybody who may use Docker on this machine can
read them with `docker inspect`. A file in the container would be no safer from them, because they can read that as well.
Let only people use Docker here who may also see and change the store.

| Volume | What it holds |
|---|---|
| `tabula-data`, or the one given to `run_live.sh` | The store, `tabula.db` |
| `tabula-backups` | One copy of each backup; the other is in `TABULA_BACKUP_FOLDER` |

The container name `tabula`, the port 8769 and the volume `tabula-backups` are fixed; there is no setting for them. If the
port is already taken, change it in two files of your clone: in `run_live.sh`, the 8769 after `-p`, and in `install.sh`, the
one in the address. Leave the 8767 next to it in `run_live.sh` alone; that is the port inside the container. If you have
written an `.mcp.json` of your own, change the port there too.

`backup.sh` tests each backup in a container called `tabula-verify` with a volume called `tabula-verify-data`. It deletes both
at the start and at the end of every run, so don't use these names for anything else.

## Build and start

`build.sh` takes the full 40-character hash of a commit and fetches it from the remote, using this machine's Git
credentials. To build from a clone instead, give its full path: `TABULA_REMOTE=<folder> sh build.sh <commit>`. The tests run
first. An existing tag is never rebuilt, so a tag always refers to the same image.

The image contains the server, the model that finds memories, and the model that checks new ones, along with the program that
runs the latter. Each download is verified against a checksum. The second model is published with components for images and
video, which that program refuses to load, so the build strips them out.

The image holds only what the server needs to run, so there is no Python and no SQLite shell in it. To look into the store
yourself, [back it up](#back-up) and read the backup, which is a text file with one row of a table per line. That way you
never touch the file the server is working with.

The [README](../README.md#start-it) shows how to create the two tokens and start the server for the first time.
`run_live.sh` waits for Docker to report `healthy`. Docker asks `/health` inside the container and allows ten minutes
for startup. A failed check changes the status without restarting the server.
If startup fails, the server gives the check time to record which component failed before exiting.
On success, `docker logs tabula` says `tabula <version> on 0.0.0.0:8767`, the address inside the container. When idle, the
server uses a little over 100 MB of memory per processor, or 2.4 GB on 21 of them. While memories are being saved or turns
are checked with the built-in model it uses about 3 GB more, which it releases two minutes after the last check.

To switch to another version, build its image, look up which volume the store is in, and then start the new image on that
same volume:

```sh
docker inspect -f '{{range .Mounts}}{{.Name}}{{end}}' tabula        # prints the volume
docker stop tabula && docker rm tabula
sh run_live.sh tabula:<tag> <volume>
```

Without a volume, `run_live.sh` takes `tabula-data`. If you have ever restored a backup, that is the old store.

The store stays in its volume. If the new version uses a newer database schema, it first copies the store to
`tabula.tables-<version>.db` in the same volume and then migrates it in a single transaction, so either everything is
migrated or nothing is. This needs free space of three times the size of the store. An older version refuses to open a store
with a newer schema, so the way back is to restore a backup. The copy stays until you remove it. If the new version computes
its embeddings differently, it recomputes all of them before it starts answering.

## Put it into the agents

```sh
export TABULA_CREDENTIALS=<the folder with the tokens>
sh install.sh            # says what would change in which file, and changes nothing
sh install.sh put        # changes it, then has each agent call the server and says which was answered
sh install.sh ask        # only has each agent call
sh install.sh out        # takes it out again
```

The script works on Linux, macOS and Windows (in Git Bash) and needs Python 3.11 or newer. It finds Codex, Antigravity
and every Claude Code account (`~/.claude` and `~/.claude-<name>`), and tells you which of these agents it did not find.
`put` and `ask` start each agent once and send it a small request, using the account it is logged in with. All of them
get the token for every tool.

The server and its token are written into each agent's own settings: `.claude.json` and `settings.json` for Claude Code,
`~/.codex/config.toml` for Codex and `~/.gemini/config/mcp_config.json` for Antigravity. The hooks of the last two go into
the `hooks.json` in the same folders. Everything else in these files is left as it was, and if the script doesn't recognise
the structure of a file, it leaves that file alone and says why.

Before changing a settings file for the first time it saves a copy as `<file>.before-tabula`. `out` takes the entries out of
the file and then deletes the copy, even if the file has been changed by others in the meantime. If other servers were
installed with the same installer, their copies may contain Tabula's entries as well; the script updates or removes those
too, so no old token stays behind in a copy.

Run `put` again whenever the token changes, and restart sessions that are already running so that they pick up the change.
If you have written the token into the `.mcp.json` of a project, change it there yourself; `put` doesn't. If this server
replaces another MCP server, `sh install.sh put <name of that server>` also removes that server's entries, including those
in the `.mcp.json` files of projects that Claude Code knows about. The copies of those files are kept in `~/.claude`, with
the project's path in their names. `out` does not bring the entries back.

Each agent also gets hooks, defined in `hooks.json`. Codex runs a new or changed hook only after you have looked at it there
with `/hooks` and trusted it.

In Claude Code, one hook tells the server before each call whether it comes from a main agent, as explained under
[Who is calling](../README.md#who-is-calling).

Another, `hooks/tabula_hook.py`, shows an agent the memories that bear on what it is about to do. After a compaction it
shows the first 100 characters of each. At any other time it shows the whole text, cut off after 3,000 characters:

| When | What the agent is shown |
|---|---|
| After its context has been compacted | The memories it saved or changed since the previous compaction, and those it had looked up most often, each as it stands today |
| When the user sends a message | Up to three memories at least 0.36 similar to the message that the agent has not read yet, closest first; nothing if none reaches 0.36 or the message is only a notice that a background program or another agent has finished |
| Before it instructs another agent, asks the user a question, or runs a command that is hard to undo: `git` commands such as `commit`, `merge`, `push` or `reset`, or commands that delete files, containers or images or end a process | The three memories closest to that text that the agent has not read yet, closest first |

The hook searches for the whole text and for up to 30 of its sentences, except very short ones. It leaves out memories that
the agent has already read since its last compaction and shows the next closest ones instead. At a user message, memories
below 0.36 similarity are left out so brief replies stay silent; for those actions, no similarity floor is applied. When
there is nothing to show, it stays silent. It stores nothing of its own: what the agent saved and looked up comes from the conversation's transcript,
and the address and the token come from the agent's own settings. In Claude Code, the project's `.mcp.json` takes precedence
over your user settings.

A search for a message usually takes about a tenth of a second, and one for long instructions to another agent up to about
three seconds. The hook waits up to eight seconds. If the answer doesn't arrive in time, the agent sees one line with the
cause and carries on; the cause is also written to `tabula_hook.log` in the settings folder. To test the hook, run
`python hooks/test_tabula_hook.py`, or `python3` where there is no `python`.

The last, `hooks/ruling_saved.py`, checks at the end of each turn in which the user wrote whether any lasting decision is
missing from what the agent saved by successful calls to `remember` or `change` (for a change to a passage, only the new
passage). Across Claude Code, Codex and Antigravity alike, which model it asks depends on whether `claude` is installed on
the machine:

- When `claude` is installed, the hook asks a Claude model through `claude -p`, sending the user's messages, up to
  600 characters from the end of what the agent had said before each, and the saved texts to your Claude account. If
  `claude` is installed and fails (no sign-in, no quota, timeout or error), the hook reports the failure once and does not
  switch to the built-in model.
- When `claude` is not installed, the hook sends the same turn data to Tabula's own server (`POST /rulings`), which checks
  each sentence locally with Tabula's built-in decision model. Nothing leaves the machine and nothing is reported about
  `claude` being absent, though the built-in model finds fewer missed decisions than Claude: on 272 recorded turns it found
  23 of 43 with an unsaved decision and stopped wrongly at 20 of 229 clean ones.

If any lasting decisions seem to be missing from those saves, the hook wakes the agent once and quotes them together.
It does nothing for agents that no person writes to. If the check fails, the hook tells the agent once what went wrong
and quotes up to 300 characters of the user's words so the agent can check for missing decisions itself. It also writes
the cause to `ruling_saved.log` next to the installed hook. To test the hook, run `python hooks/test_ruling_saved.py`,
or `python3` where there is no `python`.

The three agents don't offer hooks the same possibilities:

| | Claude Code | Codex | Antigravity |
|---|---|---|---|
| Memories after a compaction and at a message | yes | yes | yes; subagents get them at their first message too |
| Memories before an act | yes | yes, but not before it instructs another agent, since Codex encrypts that text | only for commands, and right after them, since a hook there can't show anything before |
| Reminder to save | in the background | the turn ends only after the check, usually a few seconds | as in Codex |
| Changes refused to agents started by others | by the server | by the server | by the server, and by `tabula_hook.py` for `agy -p` |

Without Claude Code on the machine, Codex and Antigravity use Tabula's built-in model through the local server instead:
nothing leaves the machine, and the agent goes on only when an unsaved decision is found (or if the server itself fails),
though the built-in model finds fewer missed decisions than Claude. The hooks were tried with Codex and Antigravity on
Windows, not yet on Linux or macOS.

## Back up

```sh
TABULA_BACKUP_FOLDER=<existing folder> sh backup.sh
```

The host needs `python3`, because `backup.sh` ends by calling `retention.sh`, which uses it. The script prints nothing to
the terminal; everything goes to `backup.log` in the backup folder, where every run leaves a line with `OK` or `FAILED`.
Older backups are deleted only after the new one has been verified, and the ten newest verified ones always stay.

A backup only counts once it has been verified. It is restored into a temporary volume, where every table must be identical,
and a server is started on that volume, which must report the right number of memories, find one by its own text, and still
be able to read one that has been replaced or forgotten, if there is any. The backup itself is `tabula-<UTC>.ndjson`, which
contains every table row by row, with a checksum and a file of counts next to it. Only the word index is left out, because a
restore builds it again. Keep the folder on a different disk from Docker's.

The folder has to be private, too, because a backup contains everything the store does. On Linux and macOS,
`ls -ld <folder>` should begin with `drwx------`; `mkdir -m 700 <folder>` makes a new one that way. A drive formatted for
Windows ignores such a mode, and macOS can ignore the owners on an external drive. On Windows, that includes a folder which
WSL shows under `/mnt`: a folder on a second drive usually takes over rights from the drive that let everybody with an
account on the PC read it, and often change it. `icacls <folder>` in PowerShell shows them and changes nothing. If it lists
`Users`, `Authenticated Users` or `Everyone`, in the language of your Windows, choose a folder inside your own user folder,
or take these groups out of this one folder under Properties > Security > Advanced, after turning off inheritance there. The
account that runs the backup must still be able to write to it.

The timer runs the backup every day at 13:15 or, if the host was down at that time, as soon as it is up again. It runs its
own copy of the scripts, in `/usr/local/lib/tabula-backup`, so you can move or delete your clone afterwards. To install it,
create `/etc/tabula/backup.env`:

```sh
TABULA_BACKUP_FOLDER=<the folder for the copies>
```

Then run the following as root in this folder, where `<user>` is a user who is allowed to use Docker, can write to the
backup folder and has a group of the same name, as is usual on Debian, Ubuntu and Fedora:

```sh
install -D -m 644 -t /usr/local/lib/tabula-backup backup.sh retention.sh tabula_backup.py \
  tabula_backup_verify_server.py tabula_retention.py wait.sh
install -m 644 -t /etc/systemd/system systemd/tabula-backup@.service systemd/tabula-backup@.timer
systemctl daemon-reload
systemctl enable --now tabula-backup@<user>.timer
systemctl start tabula-backup@<user>.service          # one now
```

To update to a newer version, run the same commands again. To remove it, run the following as root; your backups stay:

```sh
systemctl disable --now tabula-backup@<user>.timer
rm /etc/systemd/system/tabula-backup@.service /etc/systemd/system/tabula-backup@.timer
rm -r /usr/local/lib/tabula-backup
rm /etc/tabula/backup.env && rmdir /etc/tabula
systemctl daemon-reload
```

If you set `TABULA_BACKUP_SECOND` in that file to a command of your own, the timer runs it after each backup, whether or
not that backup succeeded, and the log says `second command OK` or `second command FAILED`. If the command fails, the
Tabula backup is still valid, but the run counts as failed.

## Restore

```sh
TABULA_BACKUP_FOLDER=<folder> sh restore.sh folder tabula-<UTC> tabula-restored
docker stop tabula && docker rm tabula
sh run_live.sh tabula:<tag> tabula-restored
```

Use `volume` instead of `folder` to restore from the copy in the `tabula-backups` volume. A restore always goes into a new
volume, so the old one stays as it was until you remove it. From then on, give `run_live.sh` the name of the new volume
every time you start the server. Without it, the server starts on `tabula-data`, the old store, and saves new memories
there.
