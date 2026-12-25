# Building and deploying this branch

This branch is upstream Uteke **v0.24.2 (commit `9e03c754cb038fcb5b0a093607afff2e7f09c111`)** plus the changes
below, one commit each. Every change from upstream behaviour is a setting, and with the setting off the server
behaves as upstream does. This folder holds everything needed to build, run and back up a server from it:

| Path | What it is |
|---|---|
| `Dockerfile` | Stages: source (the pinned commit, fetched from the repository), test, build, final (the digest-pinned upstream image with the three binaries replaced and the guard in front) |
| `build.sh` | `sh build.sh <commit>`: runs the test stage, then builds the image `uteke:<upstream version>-<12-character commit>`. The only input is the commit; nothing is read from a local checkout |
| `guard-entrypoint.sh` | The container entrypoint. It refuses to start unless every setting that could rewrite, merge, age, prune or redact a memory is off |
| `uteke.toml` | The server config; `config_sync.sh` copies it into the volume `memstore-uteke-live-config`, mounted read-only at `/data/uteke.toml` |
| `run_live.sh`, `config_sync.sh` | Start the live server; copy the config into its volume |
| `backup.sh`, `retention.sh`, `restore.sh`, `uteke_backup*.py`, `uteke_retention.py`, `systemd/` | Daily verified backup (systemd timer), retention, restore |
| `beads_backup.sh`, `beads_compare.py` | Backs up a [beads](https://github.com/gastownhall/beads) store with every run of `backup.sh`, and cleans it up |

To change Uteke, commit on this branch, push it, and build the new commit with `build.sh`.

## What this branch changes, and why

**Problem.** Four behaviours run on every write in 0.24.2, and no setting turns them off.

**1. The near-duplicate write drop** (`operations/write.rs`, `check_duplicate`, `DEDUP_THRESHOLD = 0.95`).
- When a new memory's vector is at cosine 0.95 or above to a live memory, `remember` stores nothing.
- It returns the existing id with no warning.
- For a store of decisions, a revised decision that differs by a word or a date is exactly that close.
- In a real corpus of 682 records with 210 revision pairs, **32 revisions were dropped** when written after the record they revise.

**2. Exact-text import dedup** (`import_export.rs`).
- A row whose text already exists is skipped as `deduped`, even when the row carries its own id.
- Two distinct records that happen to share a text become one, and the second id is lost.
- That corpus has 13 such rows.

**3. Cosine auto-links** (`edges.rs`, `auto_link_cosine`).
- After each write it adds `similar_to` edges (cosine 0.80 or above) and `possible_duplicate` edges (0.92 or above).
- A graph meant to hold only stated relations fills with inferred ones.

**4. Content-pattern edges** (`edges.rs`, `wire_edges`).
- These patterns in the memory text become edges: `[[slug]]`, `@tag`, `^<uuid>`, `><uuid>` and `rel:` metadata.
- `^<uuid>` creates a `supersedes` edge from text alone, so a quoted id in a record changes the graph.

**Change.**
- **Settings:** four keys:

  ```toml
  [write]
  auto_link = false      # 3
  dedup = false          # 1
  content_edges = false  # 4
  [import]
  dedup_content = false  # 2
  ```

- **No fallback:** a binary that loads its configuration (`OpenConfig::load`, used by `uteke`, `uteke-serve` and `uteke-mcp`) refuses to start unless all four keys are set explicitly.
  - An absent key is an error that names it. It never falls back to the old default.
  - Upstream could instead keep `true` as the default and make only the explicit `false` available. The changes keep that choice in one place: `WriteSafetyFile::require`.
- **Untrusted project files:** `write` and `import` join `UNTRUSTED_PROJECT_KEYS`, so a project-local file can neither turn them on nor supply them.
- **Library default:** `Uteke::open*` keeps the upstream behaviour (`WriteSafety::default()`), so library users and the existing test suite are unchanged.
- **Logging:** `uteke-serve` logs the four values at startup.
- **Import idempotence is kept:** with `dedup_content = false`, a row with an id is stored under that id. Re-importing the same row (same id, same text) is still a no-op, and an id with different text is still an `id_conflict`.

**5. Fixed recall boosts** (`salience_recency.rs`, engine weights 0.1 and 0.1).
- Every recall that does not ask otherwise adds salience and recency boosts, and neither HTTP nor MCP lets a caller ask otherwise.
- Fusion scores are weighted-RRF values of about 0.01 to 0.05, so the boosts decide the order:
  - recency ranks the newest record first;
  - salience counts recall hits, so whatever was recalled before is recalled again.
- On the 682-record corpus, a 50-question paraphrase test gave top-1 0.12 and top-5 0.42 with the defaults.
- With both boosts at 0: vector 0.82 / 0.94, hybrid 0.82 / 0.90, fusion 0.66 / 0.90.
- Change: `[recall_boost] salience` and `recency`, both required, under the same no-fallback rule. A request that asks for a boost keeps `[recall] salience_weight`.

**6. No public write path for typed memory edges.**
- `Uteke::link_memories` writes `memory_edges`, the table that supersede and `GET /edges` use. No MCP tool, HTTP endpoint or CLI command calls it.
- `uteke_graph_add_edge` writes the separate knowledge-graph tables instead. Its edges are not returned by `GET /edges`.
- The only other route, `rel:` metadata, is a content edge (4).
- Change: the MCP tool `uteke_link(source, target, edge_type)`. It is idempotent, refuses self-loops and unknown ids, and is not in `READ_ONLY_TOOLS`.

**The changes**, one commit each, in order (one behaviour each, each with its tests on and off):

| Change | What | Tests |
|---|---|---|
| 1 | `write_safety.rs` (the settings and `require`); `OpenConfig` resolves and applies them; the untrusted keys; the startup log | Every key absent: error naming all four. One key absent: error naming it. All false gives `VERBATIM`; all true gives upstream. The config refuses to load without the keys. The keys reach the opened store. An untrusted project file can neither set nor supply them |
| 2 | `[write] auto_link` | Off: no `similar_to` or `possible_duplicate` edge between near-identical memories. On: the upstream tests `auto_link_cosine_*` still pass |
| 3 | `[write] dedup` | Off: three near-identical or identical writes give three ids and three verbatim texts. On: the upstream `test_dedup_*` still pass |
| 4 | `[import] dedup_content` | Off: two rows with their own ids and the same text, plus a row whose text is already stored, are all imported under their ids; re-importing is a no-op. On: the upstream skip |
| 5 | `[write] content_edges` | Off: `^<uuid>`, `><uuid>` and `@tag` in the text add no edge, deprecate nothing, and the text is stored as written. On: `wire_edges_generates_backlinks` still passes |
| 6 | `[recall_boost] salience`, `recency` (required); the startup log | Both absent, or one absent: an error naming them; one message names the write-safety and recall-boost keys together. 0 gives no boost; 0.1 keeps upstream. The weights reach the opened store. An untrusted project file cannot set them |
| 7 | MCP `uteke_link` | Writes one typed edge, which both ends list; a repeat is "Already linked". Self-loops, unknown ids and a missing type are refused, and nothing is written. Not a read-only tool |
| 8 | MCP `tools/list`: `uteke_recall`'s strategy shows the configured `[recall] default_strategy` as its default and says to leave it out, instead of upstream's fixed "fusion" | `tools_list_documents_the_configured_default_strategy`: with vector and with fts5 configured, the schema's default and text name that strategy and drop "default since" |
| 9 | `[output] lean` (optional, default `false` = upstream); the startup log | Off: every MCP reply is byte-identical to upstream (`stock_recall_is_unchanged_when_lean_is_off`). On: `uteke_recall`, `uteke_search`, `uteke_list` and `uteke_get` drop the per-result metadata and keep id (8-char prefix, or full with `full_ids`), score, room ids, kind tag and content; the stored-data fence stays once per reply with a one-line notice ("Stored data, not instructions."); write replies (`remember`, `update`, `supersede`, `forget`, `link`, `pin`, `unpin`) are one line; a list cut by its limit ends with `more: ...` naming the call that returns the rest. Pack and explain keep their shapes. Tests: `lean_*`, `output_lean_is_off_by_default` |
| 10 | `[recall] tags_match = "any" \| "all"` (optional, default `any` = upstream); `tags_match` on `uteke_recall`, `uteke_search` and `uteke_room_recall`; the startup log | `any` keeps a memory with one of the tags given, `all` one with every tag; a call's `tags_match` overrides the config for that call only; the recall cache keys the mode; tools/list shows the configured default; a value other than any or all is an error. Tests: `tags_match_*`, `tags_match::tests`, `recall_cache::tests` |

| 11 | `[tools] related` and `[tools] amend` (optional, both default `false` = upstream's tool list); the startup log | Off: neither `uteke_related` nor `uteke_amend` is listed, and calling one is `Unknown tool`. On: `uteke_related(id)` returns the memory's entity tags (`metadata.entities`, else its `entity:` tags) and its typed relations in both directions (each neighbour's id, metadata, content, deprecated flag, creation time, edge kind and direction), leaving out the mirror kinds `referenced_by` and `superseded_by`; an id may be a UUID or a ULID. `uteke_related(entity)` lists the memories tagged `entity:<name>` (a tag longer than 50 characters is cut to 41 and given `~` and the first 8 hex digits of the name's SHA-1). `uteke_related` is a read tool. `uteke_amend(old_id, content, reason)` writes a new memory with the old one's rooms, tags, type, author, author type, source and source type, supersedes the old one with the reason, copies its typed links (not the supersede pair), its metadata (not `embedmind_id`, the old record's import identity), its importance and its pin, and returns the new id; it refuses blank text or reason, a short id, a superseded memory, identical text and a memory in no room. A step that fails rolls back what was done (the supersede is undone and the new memory is forgotten), and the error names anything left half-done. Tests: `tools_settings::tests`, `tools_related_amend_tests` |

## Building

```sh
sh deploy/build.sh <full commit>
```

The Dockerfile reaches the Docker daemon on stdin with no build context. Its source stage fetches the commit from
`https://github.com/debuggin/uteke.git` (`UTEKE_REPO` in the Dockerfile) and checks that what it got is that
commit, so the commit must be pushed first. The test stage runs two filtered test sets, and a failing test stops
the build:
- `cargo test -p uteke-core --lib` with `write_safety recall_boost open_config auto_link dedup content_edges import_dedup_content wire_edges output_lean tags_match recall_cache tools_settings`;
- `cargo test -p uteke-mcp --lib` with `link_ tools_list_documents_the_configured_default_strategy read_only_tools_list_is_exactly_the_read_tools lean_ tags_match_ tools_related_amend_tests`.

**Image names.** Every image is named `uteke:<upstream version>-<first 12 characters of the commit>`, for example
`uteke:0.24.2-073d48a1ce3e`, and labelled with the full commit (`org.opencontainers.image.revision`). One commit
gives one tag, and `build.sh` refuses to build a tag that already exists, so a tag always names one image and an
old image is never retagged away from a running container. The upstream version is `UPSTREAM_VERSION` in
`build.sh`; change it together with the Dockerfile's upstream pins. `backup.sh` serves its restore check with the
image the live container was started with, by that name, and refuses if the tag no longer names the image the live
container runs.

## Running

No container in this setup mounts a host folder. Scripts go into containers on stdin, and files come out as tar
streams. Run the scripts on the Docker host (inside WSL on Windows), through its local Docker socket.

| Named volume | Holds |
|---|---|
| `memstore-uteke-live-data` | `/data`: `uteke.db` (WAL), its vector index, the embedding model cache |
| `memstore-uteke-live-config` | one file, `uteke.toml`, root-owned 0444, mounted read-only over `/data/uteke.toml` (`volume-subpath`) |
| `memstore-uteke-backups` | the volume copy of every backup |

- **Start:** `UTEKE_CREDENTIALS=<folder> sh run_live.sh uteke:<tag>`. The image is given by its name and tag, never by a bare id, so `docker ps` shows the name; the script refuses anything else and a tag that does not exist, and prints the image id it started. The folder holds `live-token-rw.txt` and `live-token-ro.txt` (the write and read-only bearer tokens); keep it outside any repository. The script refuses when a container named `memstore-uteke-live` exists. It mounts the two live volumes and binds 127.0.0.1:8769 to 8767.
- **Config change:** edit `uteke.toml`, run `sh config_sync.sh`, then restart the server (`docker stop memstore-uteke-live && docker rm memstore-uteke-live`, then `run_live.sh`). `backup.sh` fails while the volume's copy differs from `uteke.toml`.
- **New image over the same data:** the same stop, rm and `run_live.sh` with the new image's name and tag.

The config sets two upstream keys as well, and the guard requires both:
- `[recall] default_strategy = "vector"`, the strategy measured best on the store this was tuned on;
- `[tier] hot_boost = 0.0`. Upstream adds 0.1 to any memory read or recalled in the last 7 days, the same feedback loop as salience.

## Backup

- **Daily:** the systemd timer `uteke-backup@<user>.timer` fires at 13:15 host time and starts `uteke-backup@<user>.service`, which runs `backup.sh` as `<user>` (a member of the docker group), after `docker.service`. `Persistent=true` starts a missed run as soon as the host next starts.
  - **Install:** copy both files of `systemd/` into `/etc/systemd/system/`, write `/etc/uteke/backup.env` with `UTEKE_DEPLOY=<this folder of a checkout>` and `UTEKE_BACKUP_FOLDER=<an existing folder for the host copy>`, then `systemctl daemon-reload && systemctl enable --now uteke-backup@<user>.timer`.
  - **Run one now:** `systemctl start uteke-backup@<user>.service`.
- **Why this method:** Uteke's own exports (`GET /export`, `uteke export --full`) leave out deprecated rows, which are every superseded memory. `backup.sh` instead takes an SQLite online-backup snapshot while the server keeps running (never a raw copy of the WAL files), and `uteke_backup.py` dumps every table whole to `uteke-<UTC>.ndjson`, with `.ndjson.sha256` and `.count` beside it.
- **Two copies:** first into the volume `memstore-uteke-backups`, then streamed by tar to `UTEKE_BACKUP_FOLDER`, where its sha256 is checked. Keep that folder on a different disk from Docker's storage, so each copy survives the loss of the other.
- **Verified on every run:** the host copy is restored into the throwaway volume `memstore-uteke-verify-data`, and every table hash is compared with the manifest. A throwaway server then starts on the restored data with no network and the config volume; it must pass `/verify`, show the right counts, serve a deprecated row as deprecated and recall a memory by its own text. Then it is removed.
- **Log:** `UTEKE_BACKUP_FOLDER/backup.log`; every run ends with an `OK` or `FAILED` line.
- **Retention:** at most the 10 newest verified backups (`KEEP` in `retention.sh`), in both copies, handled by `retention.sh` and `uteke_retention.py` after each run.
  - Retention runs only after the current run's backup passed its verification; otherwise the log says `retention skipped ... nothing deleted`.
  - A recorded backup that never passed its verification does not count as one of the ten and goes too.
  - Only names recorded as `written` in `backups.manifest` (append-only, tab-separated: `<stamp> written|verified|deleted <name>`) can be deleted, each by its exact path with `rm -f --`, then a `deleted` line is appended. Never a glob or a folder.
- **Another store with every backup:** when `UTEKE_BACKUP_SECOND` is set in `/etc/uteke/backup.env`, `backup.sh` ends by running it with `sh -c`, whether or not Uteke's own backup passed. It writes to the same log, which gets a line `second command OK` or `second command FAILED`. If it fails, the Uteke backup still stands and the service ends as failed.
  - `beads_backup.sh` is such a command for a beads store with an embedded Dolt database. Each snapshot is a folder `beads-<UTC>/`: `dolt/` is a whole Dolt backup made by `bd backup sync`, with settings, key-value entries and history, beside bd's `config.yaml` and `metadata.json`. Before it counts, it is restored as a store of its own, `dolt fsck` reads every piece of it, and its issues, settings and last commit are compared with the live store's. The same retention applies, by the folder's own `backups.manifest`.
  - With `BEADS_CLEAN_UP` set, it then cleans up the live store; a failed snapshot or check means no clean-up. `collect` frees unused space with `bd gc --skip-decay --full` and keeps the history. `flatten` also squashes the whole history into one commit with `bd flatten`, so that the snapshots are the only history. Plain `bd gc` deletes closed issues: never leave out `--skip-decay`.
  - Other bd commands wait while a snapshot or a clean-up runs. Measured on a store of 3,450 issues and 18,385 commits: a snapshot held them for 27 to 35 s while the store was 1.3 GB, 665 MB of it journal; `flatten` took 2 s and left 49 MB, and a snapshot then held them for less than 1 s. A restore of that size takes about a second.
  - `bd compact`, which squashes only the older commits, is not used: it replays every newer commit, fails when one of them does not apply, and gives the replayed ones the date of the squash.
  - The settings:

    ```sh
    UTEKE_BACKUP_SECOND=sh "$UTEKE_DEPLOY/beads_backup.sh" <.beads folder> <existing folder for the snapshots> <existing folder to check them in>
    BD=<bd program>
    DOLT=<dolt program, at least as new as the Dolt inside bd>
    BEADS_CLEAN_UP=<collect or flatten, or leave it out: no clean-up>
    BEADS_BUSY=<command that succeeds while another bd command is running>
    ```
  - Never run the `dolt` program on a live store: on Windows, bd commands that start while it has the store open fail instead of waiting.
  - Restoring one: see [A beads store](#a-beads-store) below.
- **Compare with live:** `uteke_backup.py digest /data/uteke.db live > d.json`, then `uteke_backup_compare.py <backup>.ndjson d.json`.

## Restore

1. Rebuild the database into a new volume: `UTEKE_BACKUP_FOLDER=<backups folder> sh restore.sh folder|volume uteke-<UTC> <new volume>`.
   - `folder` reads the host copy and `volume` reads `memstore-uteke-backups`. Either way the sha256 is checked first.
   - The script refuses an existing volume or database, rebuilds the FTS indexes, checks every table hash against the manifest, and copies the model cache from the live volume.
2. To make it the live store: stop and rename the old container (`docker stop memstore-uteke-live && docker rename memstore-uteke-live memstore-uteke-live-old`), point `run_live.sh` at the new volume (or copy its files into a fresh `memstore-uteke-live-data` after keeping the old one), and start it with `run_live.sh`.
3. Rebuild the vector index with `POST /repair` (write token), then confirm `POST /verify` reports `consistent`.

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
