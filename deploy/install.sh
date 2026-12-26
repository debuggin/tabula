#!/bin/sh
# Puts Tabula into every agent on this machine, with its hook and its skill: each account of Claude Code, Codex and
# Antigravity, on Windows, Linux and macOS.
#   TABULA_CREDENTIALS=<folder> sh install.sh [show]      says what would change, and changes nothing
#   TABULA_CREDENTIALS=<folder> sh install.sh put         changes it, then makes each agent call the server
#   TABULA_CREDENTIALS=<folder> sh install.sh out         takes it out again
#   TABULA_CREDENTIALS=<folder> sh install.sh ask         only makes each agent call
# The folder is the one that run_live.sh takes. A server whose entries go when this one comes is named after the first
# word: sh install.sh put <its name>. Run it where the agents run.
# The program that does it is agents.py of Pensum, which knows no server by itself; the clone of Pensum lies beside this
# one.
set -eu
: "${TABULA_CREDENTIALS:?name the folder with live-token-rw.txt and live-token-ro.txt}"
HERE=$(dirname "$0")
AGENTS=$HERE/../../pensum/deploy/agents.py
[ -f "$AGENTS" ] || { echo "install: $AGENTS is not there; the clone of Pensum belongs beside this one" >&2; exit 1; }
# Codex and Antigravity get the token that only reads.
for PYTHON in python3 python; do
  "$PYTHON" -c 'import tomllib' 2>/dev/null && exec "$PYTHON" "$AGENTS" "${1:-show}" "$HERE" tabula \
    http://127.0.0.1:8769/mcp "$TABULA_CREDENTIALS/live-token-rw.txt" "$TABULA_CREDENTIALS/live-token-ro.txt" \
    list '{"limit": 1}' "${2:-}"
done
echo "install: this needs Python 3.11 or newer" >&2
exit 1
