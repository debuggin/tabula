#!/bin/sh
# Startup guard for the shared memory server. It refuses to start Uteke unless every setting
# that could rewrite, merge, age, prune, redact or auto-supersede a memory is off, so the
# stored memories stay word for word and change only by an explicit call. Then it hands over
# to the image's own entrypoint.
set -eu

CONFIG="${UTEKE_HOME:-/data}/uteke.toml"
[ -f "$CONFIG" ] || { echo "memory-guard: $CONFIG is missing; refusing to start" >&2; exit 64; }

# value SECTION KEY: the value of KEY inside [SECTION], quotes and spaces stripped.
value() {
  awk -v want="[$1]" -v key="$2" '
    /^[ ]*[[]/ { gsub(/[ ]/, ""); section = $0; next }
    section == want {
      line = $0
      sub(/#.*/, "", line)
      n = index(line, "=")
      if (n == 0) next
      k = substr(line, 1, n - 1); v = substr(line, n + 1)
      gsub(/[ "]/, "", k); gsub(/[ "]/, "", v)
      if (k == key) print v
    }' "$CONFIG"
}

fail=0
need() {  # need SECTION KEY EXPECTED [ENV_OVERRIDE]
  got="$(value "$1" "$2")"
  if [ -n "${4:-}" ]; then
    env_value="$(printenv "$4" || true)"
    [ -n "$env_value" ] && got="$env_value"
  fi
  if [ "$got" != "$3" ]; then
    echo "memory-guard: [$1] $2 must be $3 (found '${got:-unset}')" >&2
    fail=1
  fi
}

need privacy mode off UTEKE_PRIVACY_MODE
need aging enabled false
need maintenance auto_aging_enabled false
need maintenance auto_dream_enabled false
need lifecycle soft_delete_only true
need lifecycle auto_aging_enabled false
need lifecycle auto_prune_enabled false
need capture enabled false
# The settings below exist only in this branch's build:
# upstream 0.24.2 hard-codes all four on. The server itself also refuses a config
# without them; this check runs first so the reason is printed before anything starts.
need write auto_link false
need write dedup false
need write content_edges false
need import dedup_content false
# [recall_boost]: upstream adds salience (which counts recall hits) and recency to every recall
# at 0.1, which outweighs the fusion relevance score; recall ranks by relevance alone.
need recall_boost salience 0.0
need recall_boost recency 0.0
# The strategy measured best on this deployment's store (see uteke.toml); upstream's default is fusion.
need recall default_strategy vector UTEKE_RECALL_STRATEGY
# Upstream adds 0.1 to memories accessed in the last 7 days; every recall hit is an access.
need tier hot_boost 0.0

if [ "$fail" -ne 0 ]; then
  echo "memory-guard: refusing to start: a setting could rewrite, merge, age, prune or redact memories" >&2
  exit 64
fi
echo "memory-guard: all rewrite, merge, ageing, pruning, redaction and auto-supersede settings are off"
exec /usr/local/bin/entrypoint.sh "$@"
