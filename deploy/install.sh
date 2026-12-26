#!/bin/sh
# Puts this server into every agent on this machine: each account of Claude Code, Codex and Antigravity.
#   sh install.sh [show]      says what would change, and changes nothing
#   sh install.sh put         changes it, then makes each agent call the server and says which was answered
#   sh install.sh out         takes it out again
#   sh install.sh ask         only makes each agent call
# A server whose entries go when this one comes is named after the first word: sh install.sh put <its name>
# Run it where the agents run, with both tokens set in the environment as they have it.
# The program that does it is agents.py of Pensum, which knows no server by itself; the clone of Pensum lies beside this
# one.
set -eu
NAME=tabula
URL=http://127.0.0.1:8769/mcp
TOKEN=TABULA_TOKEN
READ_ONLY_TOKEN=TABULA_READ_ONLY_TOKEN # for Codex and Antigravity
AGENTS=$(dirname "$0")/../../pensum/deploy/agents.py
[ -f "$AGENTS" ] || { echo "install: $AGENTS is not there; the clone of Pensum belongs beside this one" >&2; exit 1; }
PYTHON=$(command -v python || command -v python3)
exec "$PYTHON" "$AGENTS" "${1:-show}" "$NAME" "$URL" "$TOKEN" "$READ_ONLY_TOKEN" list '{"limit": 1}' "${2:-}"
