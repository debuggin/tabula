#!/bin/sh
# Build the Uteke image of one pinned commit of this branch, fetched from the repository's remote:
# tests first (a failing test stops the build), then the image.
#   sh build.sh COMMIT            (the full 40-character commit; UTEKE_TAG names the image)
# Prints the image id; pin the container to it (run_live.sh IMAGE_ID).
#
# The Dockerfile goes to the daemon on stdin with no build context: the source is fetched inside the build from
# the repository the Dockerfile names (UTEKE_REPO) at COMMIT, so nothing depends on a local checkout. The Docker
# client's own environment (DOCKER_HOST and so on) chooses the daemon.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd)"
COMMIT="${1:-}"
case "$COMMIT" in
    *[!0-9a-f]* | "") COMMIT_OK=no ;;
    *) COMMIT_OK=yes ;;
esac
if [ "$COMMIT_OK" != yes ] || [ "${#COMMIT}" -ne 40 ]; then
    echo "build.sh: give the full 40-character lowercase commit to build, e.g. sh build.sh <commit>; got '$COMMIT'" >&2
    exit 2
fi
if [ -z "${UTEKE_TAG:-}" ]; then
    echo "build.sh: UTEKE_TAG is not set; name the image to build (for example uteke:<version>-<build>)" >&2
    exit 2
fi
export DOCKER_BUILDKIT=1

echo "build.sh: tests (target test) of $COMMIT"
docker build --progress=plain --build-arg "UTEKE_COMMIT=$COMMIT" --target test -t "$UTEKE_TAG-test" - < "$HERE/Dockerfile"
echo "build.sh: image $UTEKE_TAG"
docker build --progress=plain --build-arg "UTEKE_COMMIT=$COMMIT" -t "$UTEKE_TAG" - < "$HERE/Dockerfile"
docker image inspect "$UTEKE_TAG" --format 'build.sh: {{.Id}} {{index .Config.Labels "org.opencontainers.image.revision"}}'
