#!/bin/sh
# Builds the image tabula:<first 12 characters of the commit> from a commit in the repository on the remote: its tests
# first, then the image. It reads nothing else, so it works in a folder without a checkout, and a commit that was not
# pushed is refused.
#   sh build.sh COMMIT      (all 40 characters)
# One commit gives one tag, and a tag that is there is not built again, so a tag always names one image. Git asks the
# remote with the login it has on this machine; none of it goes into the image. TABULA_REMOTE names another place that has
# the commit, for example a clone on this machine by its whole path.
set -eu
REMOTE=${TABULA_REMOTE:-https://github.com/debuggin/tabula.git}
COMMIT=${1:?give the commit to build}
case $COMMIT in *[!0-9a-f]*) WHOLE=no ;; *) WHOLE=yes ;; esac
if [ "$WHOLE" = no ] || [ "${#COMMIT}" -ne 40 ]; then
  echo "build: give all 40 characters of the commit; '$COMMIT' is not that" >&2
  exit 2
fi
IMAGE=tabula:$(printf '%s' "$COMMIT" | cut -c1-12)
if docker image inspect "$IMAGE" >/dev/null 2>&1; then
  echo "build: $IMAGE is there already" >&2
  exit 1
fi
SOURCE=$(mktemp -d)
trap 'rm -rf "$SOURCE"' EXIT
trap 'exit 1' INT TERM
git init -q --bare "$SOURCE"
if ! git -C "$SOURCE" fetch -q --depth 1 "$REMOTE" "$COMMIT"; then
  echo "build: $REMOTE did not give $COMMIT; git says why above" >&2
  exit 1
fi
git -C "$SOURCE" -c core.autocrlf=false -c core.eol=lf archive -o "$SOURCE/source.tar" "$COMMIT"
docker build --progress=plain -f deploy/Dockerfile --target test - < "$SOURCE/source.tar"
docker build --progress=plain -f deploy/Dockerfile --build-arg "TABULA_COMMIT=$COMMIT" -t "$IMAGE" - \
  < "$SOURCE/source.tar"
echo "build: $IMAGE"
