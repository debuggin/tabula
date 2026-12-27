# Running Tabula

Tabula runs as one container. These scripts build it, start it, put it into the agents, and back it up. They run on the
Docker host, on Linux or in WSL, but for `install.sh`, which runs where the agents do. No container sees a folder of the
host: scripts go in and backups come out as streams.

| Script | What it does |
|---|---|
| `build.sh COMMIT` | Builds the image `tabula:<first 12 characters of the commit>` |
| `run_live.sh IMAGE [VOLUME]` | Starts the container `tabula` on `http://127.0.0.1:8769/mcp`, for this machine only |
| `install.sh show\|put\|out\|ask` | Puts the server and its hooks into every agent on this machine, or takes them out |
| `backup.sh` | Backs up the store while the server works, tries the backup, and keeps the ten newest |
| `restore.sh folder\|volume BACKUP VOLUME` | Puts a backup into a new volume |

The rest is what these call, and in `systemd/` the timer for the backup.

| Setting | Taken by | What it names |
|---|---|---|
| `TABULA_CREDENTIALS` | `run_live.sh`, `install.sh` | The folder with `live-token-rw.txt`, for every tool, and `live-token-ro.txt`, for those that only read; keep it outside any repository |
| `TABULA_BACKUP_FOLDER` | `backup.sh`, `restore.sh` | An existing folder for the copies of the backups |
| `TABULA_BACKUP_SECOND` | `backup.sh` | A command to run after each backup, if there is one |
| `TABULA_REMOTE` | `build.sh` | Another place that has the commit, such as the whole path of a clone; without it `https://github.com/debuggin/tabula.git` |

`run_live.sh` and `install.sh` need the same folder of tokens. `~` in WSL is another folder than `~` in the shell of Git
on Windows; what is `/mnt/c/Users/<you>` in the one is `/c/Users/<you>` in the other.

| Volume | What it holds |
|---|---|
| `tabula-data`, or the one given to `run_live.sh` | The store, `tabula.db` |
| `tabula-backups` | One copy of each backup; the other is in `TABULA_BACKUP_FOLDER` |

The name `tabula`, the port 8769 and the volume `tabula-backups` are fixed; there is no setting for them. If something
else has the port already, change it in two files of your clone: in `run_live.sh` the 8769 after `-p`, and in `install.sh`
the one in the address. The 8767 beside it is the port inside the container and stays. An `.mcp.json` of your own names the
port too.

## Build and start

`build.sh` takes all 40 characters of a commit and fetches it from the remote, with the login git has on this machine. To
build from a clone instead, name it by its whole path: `TABULA_REMOTE=<folder> sh build.sh <commit>`. It runs the tests
first. A tag that is there is never built again, so a tag always names one program.

The image holds the server, the model that finds memories, and the model that reads new ones, with the program that runs
it. Each is fetched under its checksum. The published file of the second model holds parts for pictures too, which that
program refuses, so the build leaves them out.

The [README](../README.md#start-it) shows how to make the two tokens and start the server for the first time.
`docker logs tabula` then says `tabula <version> on 0.0.0.0:8767`, which is the address inside the container. At rest
the server takes a good 100 MB for each processor, 2.4 GB on 21 of them. While memories are saved it takes about 3 GB
more, and gives them back two minutes after the last one.

For another version, build its image, and then:

```sh
docker stop tabula && docker rm tabula
sh run_live.sh tabula:<tag>
```

The store stays in its volume. When the new version has newer tables, it first copies the store into the same volume as
`tabula.tables-<version>.db` and then brings it to them, all of it or nothing. That needs three times the size of the
store free. An older version refuses a store with newer tables, so the way back is a backup. The copy stays until you
remove it. When the new version makes its vectors in another way, it makes all of them anew before it answers.

## Put it into the agents

```sh
export TABULA_CREDENTIALS=<the folder with the tokens>
sh install.sh            # says what would change in which file, and changes nothing
sh install.sh put        # changes it, then has each agent call the server and says which was answered
sh install.sh ask        # only has each agent call
sh install.sh out        # takes it out again
```

The program behind it is `deploy/agents.py` of [Pensum](https://github.com/debuggin/pensum), so a clone of Pensum has to lie
beside this one, as `../pensum` seen from the root of the repository. Without it `install.sh` stops and names the path.
[Pensum's page](https://github.com/debuggin/pensum/blob/main/deploy/README.md#put-it-into-the-agents) says which agents it
finds, which files it changes, and how it takes the place of another server. Claude Code gets the token for every tool,
Codex and Antigravity the one that only reads.

Claude Code also gets two hooks from `hooks.json`. One tells the server before each call whether a main agent makes it, as
[Who is calling](../README.md#who-is-calling) explains.

The other, `hooks/ruling_saved.py`, runs in the background when a turn has ended. If the user wrote something in it that
sounds like a ruling and nothing was saved, it wakes the agent once with those words. To tell, it asks a Claude model
through `claude -p` on the same account, so what the user wrote in that turn goes there once more. Nobody waits for it, and
it does nothing for agents that no person writes to. When the model gives no answer the agent is told so once, and the
cause goes into `ruling_saved.log` beside the program. `python hooks/test_ruling_saved.py` tests it.

## Back up

```sh
TABULA_BACKUP_FOLDER=<existing folder> sh backup.sh
```

It needs `python3` on the host, for `retention.sh`, which it calls at the end. It says nothing on the screen; all goes
into `backup.log` in that folder, where every run ends with a line `OK` or `FAILED`. A failed run deletes no older
backup. A backup counts only after it was restored into a volume of its own with every table the same, and a server
started on it that counted its memories right, found one by its own text, and could still read one that is gone. It is
`tabula-<UTC>.ndjson`, every table row by row, with its checksum and its counts beside it. Keep the folder on another
disk than Docker's.

The timer does it every day at 13:15, or as soon as the host is up again. To install it, write `/etc/tabula/backup.env`:

```sh
TABULA_DEPLOY=<this folder>
TABULA_BACKUP_FOLDER=<the folder for the copies>
```

Then, as root, with the name of a user who may use Docker:

```sh
cp systemd/tabula-backup@.service systemd/tabula-backup@.timer /etc/systemd/system/
systemctl daemon-reload
systemctl enable --now tabula-backup@<user>.timer
systemctl start tabula-backup@<user>.service          # one now
```

With `TABULA_BACKUP_SECOND` in that file the same timer serves another store too. The command runs after each backup,
whether that one passed or not, and the log says `second command OK` or `second command FAILED`. When it fails, the backup
of Tabula still stands, and the run counts as failed. For Pensum it is
`PENSUM_BACKUPS=<folder> sh <clone of Pensum>/deploy/backup.sh`.

## Restore

```sh
TABULA_BACKUP_FOLDER=<folder> sh restore.sh folder tabula-<UTC> tabula-restored
docker stop tabula && docker rm tabula
sh run_live.sh tabula:<tag> tabula-restored
```

With `volume` in place of `folder` it takes the copy in the volume `tabula-backups`. A restore only ever goes into a new
volume, so the old one stays as it was until you remove it.
