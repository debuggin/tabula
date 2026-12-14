#!/bin/sh
# Build the Uteke image of one pinned commit of this branch, fetched from the repository's remote:
# tests first (a failing test stops the build), then the image.
#   sh build.sh COMMIT            (the full 40-character commit)
# The image is named uteke:<upstream version>-<first 12 characters of COMMIT>, for example
# uteke:0.24.2-073d48a1ce3e. One commit gives one tag, and build.sh refuses a tag that already exists, so a tag
# always names one image. Start the server with that name (run_live.sh uteke:<tag>).
#
# The Dockerfile goes to the daemon on stdin with no build context: the source is fetched inside the build from
# the repository the Dockerfile names (UTEKE_REPO) at COMMIT, so nothing depends on a local checkout. The Docker
# client's own environment (DOCKER_HOST and so on) chooses the daemon.
set -eu

HERE="$(cd "$(dirname "$0")" && pwd)"
# The upstream release this branch is based on; change it with the Dockerfile's upstream pins.
UPSTREAM_VERSION=0.24.2
COMMIT="${1:-}"
case "$COMMIT" in
    *[!0-9a-f]* | "") COMMIT_OK=no ;;
    *) COMMIT_OK=yes ;;
esac
if [ "$COMMIT_OK" != yes ] || [ "${#COMMIT}" -ne 40 ]; then
    echo "build.sh: give the full 40-character lowercase commit to build, e.g. sh build.sh <commit>; got '$COMMIT'" >&2
    exit 2
fi
IMAGE="uteke:$UPSTREAM_VERSION-$(printf '%s' "$COMMIT" | cut -c1-12)"
if docker image inspect "$IMAGE" >/dev/null 2>&1; then
    echo "build.sh: $IMAGE already exists ($(docker image inspect "$IMAGE" --format '{{.Id}}')); a tag names one image, so it is not rebuilt" >&2
    exit 1
fi
export DOCKER_BUILDKIT=1

echo "build.sh: tests (target test) of $COMMIT"
docker build --progress=plain --build-arg "UTEKE_COMMIT=$COMMIT" --target test - < "$HERE/Dockerfile"
echo "build.sh: image $IMAGE"
docker build --progress=plain --build-arg "UTEKE_COMMIT=$COMMIT" -t "$IMAGE" - < "$HERE/Dockerfile"
docker image inspect "$IMAGE" --format "build.sh: $IMAGE {{.Id}} {{index .Config.Labels \"org.opencontainers.image.revision\"}}"
