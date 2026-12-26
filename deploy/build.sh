#!/bin/sh
# Build the image of one pinned commit, fetched from the repository's remote:
# tests first (a failing test stops the build), then the image.
#   sh build.sh COMMIT            (the full 40-character commit)
# The image is named tabula:<first 12 characters of COMMIT>, for example tabula:073d48a1ce3e.
# One commit gives one tag, and build.sh refuses a tag that already exists, so a tag
# always names one image. Start the server with that name (run_live.sh tabula:<tag>).
#
# The Dockerfile goes to the daemon on stdin with no build context: the source is fetched inside the build from
# the repository the Dockerfile names (TABULA_REPO) at COMMIT, so nothing depends on a local checkout. The Docker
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
IMAGE="tabula:$(printf '%s' "$COMMIT" | cut -c1-12)"
if docker image inspect "$IMAGE" >/dev/null 2>&1; then
    echo "build.sh: $IMAGE already exists ($(docker image inspect "$IMAGE" --format '{{.Id}}')); a tag names one image, so it is not rebuilt" >&2
    exit 1
fi
export DOCKER_BUILDKIT=1

echo "build.sh: tests (target test) of $COMMIT"
docker build --progress=plain --build-arg "TABULA_COMMIT=$COMMIT" --target test - < "$HERE/Dockerfile"
echo "build.sh: image $IMAGE"
docker build --progress=plain --build-arg "TABULA_COMMIT=$COMMIT" -t "$IMAGE" - < "$HERE/Dockerfile"
docker image inspect "$IMAGE" --format "build.sh: $IMAGE {{.Id}} {{index .Config.Labels \"org.opencontainers.image.revision\"}}"
