# Building, running and backing up

| Path | What it is |
|---|---|
| `Dockerfile`, `build.sh` | `sh build.sh <commit>` fetches that commit from the repository, runs its tests, and builds the image `tabula:<first 12 characters of the commit>` |
| `run_live.sh` | Starts the live server |
| `install.sh` | Puts the server, its hook and its skill into every agent on this machine, or takes them out |
| `SKILL.md`, `hooks.json` | The skill, and the hooks for each agent |
| `backup.sh`, `retention.sh`, `restore.sh`, `tabula_backup*.py`, `tabula_retention.py`, `systemd/` | Daily verified backup (systemd timer), retention, restore |
| `beads_backup.sh`, `beads_compare.py` | Backs up a [beads](https://github.com/gastownhall/beads) store with every run of `backup.sh`, and cleans it up |

## Building

The Dockerfile reaches the Docker daemon on stdin with no build context, so the commit must be pushed first. The image holds
the program, ONNX Runtime with the embedding model, and llama-server with the decision model; each download is pinned by its
SHA-256. One commit gives one
tag, and `build.sh` refuses a tag that exists, so a tag always names one image. The full commit is in the label
`org.opencontainers.image.revision`.

## Running

Run the scripts on the Docker host (inside WSL on Windows), through its local Docker socket. No container mounts a host
folder: scripts go into containers on stdin, and files come out as tar streams.

| Named volume | Holds |
|---|---|
| `tabula-data` | `/data/tabula.db`, the whole store |
| `tabula-backups` | the volume copy of every backup |

`TABULA_CREDENTIALS=<folder> sh run_live.sh tabula:<tag>` starts the server on 127.0.0.1:8769. The folder holds
`live-token-rw.txt` and `live-token-ro.txt`, the tokens for every tool and for those that only read; keep it outside any
repository. The script refuses when a container named `tabula` exists.

The server needs about 3 GB more while memories are saved, and gives them back two minutes after the last one. Run it in
its container only: there the model's program ends with the server even when the server is killed.

The settings are the environment variables named at the top of `src/main.rs`. The image sets all but the tokens.

New image over the same data: `docker stop tabula && docker rm tabula`, then `run_live.sh` with the
new image's name.

An image with newer tables brings the store to them when it starts. Before that it copies the store into the same volume as
`tabula.tables-<version>.db`, so three times the size of the store has to be free. When something would be lost or the
container is stopped on the way, the store stays as it was. An older image refuses a store with newer tables; to go back,
restore a backup. The copy stays until you remove it.

## Putting it into the agents

```
export TABULA_CREDENTIALS=<the folder with the tokens>
sh install.sh            says what would change in which file, and changes nothing
sh install.sh put        changes it, then makes each agent call the server and says which was answered
sh install.sh out        takes it out again
sh install.sh ask        only makes each agent call
```

Run it where the agents run, on Windows (in the shell of Git), Linux or macOS; it needs Python 3.11 or newer. It puts in the
server, the hooks for Claude Code (`hooks.json`) and the skill (`SKILL.md`). The token goes into the agents' own settings: Claude
Code gets the one for every tool, Codex and Antigravity the one that only reads.

A second hook of Claude Code, `hooks/ruling_saved.py`, runs in the background when a turn has ended. When the user's own words
hold a ruling and nothing was saved, it wakes the agent once with these words; for that it asks a model through `claude -p`, on the
same account. It does nothing for agents no person writes to, and nobody waits for it. When the model gives no answer, the agent is
told so once, and the cause goes into `ruling_saved.log` beside the program. `python hooks/test_ruling_saved.py` tests it.

The program behind it is `deploy/agents.py` of [Pensum](https://github.com/debuggin/pensum), whose clone lies beside this one
(`../pensum`); without it `install.sh` stops and names the path. Pensum's README says which entries it makes. When this server
takes the place of another, `sh install.sh put <name of that one>` takes the entries of that one out.

## Backup

- **Daily:** the systemd timer `tabula-backup@<user>.timer` fires at 13:15 host time and starts `tabula-backup@<user>.service`, which runs `backup.sh` as `<user>` (a member of the docker group), after `docker.service`. `Persistent=true` starts a missed run as soon as the host next starts.
  - **Install:** copy both files of `systemd/` into `/etc/systemd/system/`, write `/etc/tabula/backup.env` with `TABULA_DEPLOY=<this folder of a checkout>` and `TABULA_BACKUP_FOLDER=<an existing folder for the host copy>`, then `systemctl daemon-reload && systemctl enable --now tabula-backup@<user>.timer`.
  - **Run one now:** `systemctl start tabula-backup@<user>.service`.
- **How:** an SQLite online-backup snapshot while the server keeps running (never a raw copy of the WAL files); `tabula_backup.py` writes every table whole to `tabula-<UTC>.ndjson`, with `.ndjson.sha256` and `.count` beside it.
- **Two copies:** first into the volume `tabula-backups`, then streamed by tar to `TABULA_BACKUP_FOLDER`, where its sha256 is checked. Keep that folder on a different disk from Docker's storage, so each copy survives the loss of the other.
- **Verified on every run:** the host copy is restored into the throwaway volume `tabula-verify-data`, and every table hash is compared with the manifest. A throwaway server of the live image then starts on it with no network; it must count the living memories right, find one by its own text and still read one that is gone. Then it is removed.
- **Log:** `TABULA_BACKUP_FOLDER/backup.log`; every run ends with an `OK` or `FAILED` line.
- **Retention:** at most the 10 newest verified backups (`KEEP` in `retention.sh`), in both copies, after each run whose own backup passed.
  - A recorded backup that never passed its verification does not count as one of the ten and goes too.
  - Only names recorded as `written` in `backups.manifest` (append-only, tab-separated: `<stamp> written|verified|deleted <name>`) can be deleted, each by its exact path with `rm -f --`, then a `deleted` line is appended. Never a glob or a folder.
- **Another store with every backup:** when `TABULA_BACKUP_SECOND` is set in `/etc/tabula/backup.env`, `backup.sh` ends by running it with `sh -c`, whether or not the first backup passed. It writes to the same log, which gets a line `second command OK` or `second command FAILED`. If it fails, the first backup still stands and the service ends as failed.
  - `beads_backup.sh` is such a command for a beads store with an embedded Dolt database. Each snapshot is a folder `beads-<UTC>/`: `dolt/` is a whole Dolt backup made by `bd backup sync`, with settings, key-value entries and history, beside bd's `config.yaml` and `metadata.json`. Before it counts, it is restored as a store of its own, `dolt fsck` reads every piece of it, and its issues, settings and last commit are compared with the live store's. The same retention applies, by the folder's own `backups.manifest`.
  - With `BEADS_CLEAN_UP` set, it then cleans up the live store; a failed snapshot or check means no clean-up. `collect` frees unused space with `bd gc --skip-decay --full` and keeps the history. `flatten` also squashes the whole history into one commit with `bd flatten`, so that the snapshots are the only history. Plain `bd gc` deletes closed issues: never leave out `--skip-decay`.
  - Other bd commands wait while a snapshot or a clean-up runs. Measured on a store of 3,450 issues and 18,385 commits: a snapshot held them for 27 to 35 s while the store was 1.3 GB, 665 MB of it journal; `flatten` took 2 s and left 49 MB, and a snapshot then held them for less than 1 s. A restore of that size takes about a second.
  - `bd compact`, which squashes only the older commits, is not used: it replays every newer commit, fails when one of them does not apply, and gives the replayed ones the date of the squash.
  - The settings:

    ```sh
    TABULA_BACKUP_SECOND=sh "$TABULA_DEPLOY/beads_backup.sh" <.beads folder> <existing folder for the snapshots> <existing folder to check them in>
    BD=<bd program>
    DOLT=<dolt program, at least as new as the Dolt inside bd>
    BEADS_CLEAN_UP=<collect or flatten, or leave it out: no clean-up>
    BEADS_BUSY=<command that succeeds while another bd command is running>
    ```
  - Never run the `dolt` program on a live store: on Windows, bd commands that start while it has the store open fail instead of waiting.
  - Restoring one: see [A beads store](#a-beads-store) below.
- **Compare with live:** `tabula_backup.py digest /data/tabula.db live > d.json`, then `tabula_backup_compare.py <backup>.ndjson d.json`.

## Restore

1. `TABULA_BACKUP_FOLDER=<backups folder> sh restore.sh folder|volume tabula-<UTC> <new volume>` rebuilds the store in a new volume.
   - `folder` reads the host copy and `volume` reads `tabula-backups`. Either way the sha256 is checked first.
   - The script refuses an existing volume or store, rebuilds the word index, and checks every table hash against the manifest.
2. To make it the live store: stop and rename the old container (`docker stop tabula && docker rename tabula tabula-old`), point `run_live.sh` at the new volume, and start it with `run_live.sh`.

### A beads store

A snapshot made by `beads_backup.sh` is restored into a new folder beside the damaged store, never over it. `<database>` is `dolt_database` in the snapshot's `metadata.json`.

```sh
mkdir -p <new>/.beads/embeddeddolt
cp <snapshot>/config.yaml <snapshot>/metadata.json <new>/.beads/
cd <new>/.beads/embeddeddolt
dolt sql -q "call dolt_backup('restore', 'file://<absolute path of snapshot>/dolt', '<database>')"
export BEADS_DIR=<new>/.beads
bd count
bd ready
```

`BEADS_DIR` keeps bd off the live store. To switch over, with no bd command running: rename the damaged `.beads`, and move the restored one into its place. Keep the damaged one until the restored one has been used.
