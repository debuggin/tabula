#!/bin/sh
# A start ends at Docker's first success, failure or restart.
set -eu
name=${1:?give the container name}
while :; do
  state=$(docker inspect -f '{{.State.Status}} {{.State.Health.Status}} {{.RestartCount}}' "$name")
  case "$state" in
    "running healthy 0") echo "$name is healthy"; exit 0 ;;
    "running starting 0") sleep 1 ;;
    *)
      echo "$name failed to start ($state). Check docker logs $name." >&2
      docker inspect -f '{{range .State.Health.Log}}{{println .Output}}{{end}}' "$name" >&2
      exit 1 ;;
  esac
done
