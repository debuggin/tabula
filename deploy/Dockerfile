# syntax=docker/dockerfile:1
# Uteke from this branch of the repository (upstream v0.24.2, 9e03c754, plus the changes listed in
# deploy/README.md), fetched at a pinned commit and built on top of the pinned upstream image (its ONNX Runtime,
# entrypoint and user are kept; only the three binaries are replaced and the guard is put in front).
#
# deploy/build.sh sends this file with no build context and passes the commit; nothing is read from a local
# checkout.
#
#   source  the pinned commit, fetched from UTEKE_REPO
#   test    the tests of this branch's changes (build.sh runs this target first; a failure stops the build)
#   build   release binaries
#   final   upstream image + built binaries + guard entrypoint

ARG UPSTREAM_IMAGE=codecoradev/uteke@sha256:960d4ab8a25b5732b6e1356de30c6245bf7c08910d863c16fc66353140d17726

FROM rust:1-trixie AS source
ARG UTEKE_REPO=https://github.com/debuggin/uteke.git
ARG UTEKE_COMMIT
ARG CARGO_JOBS=6
SHELL ["/bin/bash", "-o", "pipefail", "-c"]
RUN test -n "$UTEKE_COMMIT" || { echo "Dockerfile: UTEKE_COMMIT is not set; build with deploy/build.sh COMMIT" >&2; exit 1; }
RUN apt-get update && apt-get install -y --no-install-recommends git clang cmake && rm -rf /var/lib/apt/lists/*
WORKDIR /src/uteke
RUN git init -q . \
 && git fetch -q --depth 1 "$UTEKE_REPO" "$UTEKE_COMMIT" \
 && git checkout -q FETCH_HEAD \
 && test "$(git rev-parse HEAD)" = "$UTEKE_COMMIT"

FROM source AS test
ARG CARGO_JOBS
RUN --mount=type=cache,id=uteke-cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=uteke-target-test,target=/src/uteke/target \
    cargo test -j "$CARGO_JOBS" -p uteke-core --lib -- \
      write_safety recall_boost open_config auto_link dedup content_edges import_dedup_content wire_edges \
      output_lean tags_match recall_cache tools_settings \
    2>&1 | tail -n 90 \
 && cargo test -j "$CARGO_JOBS" -p uteke-mcp --lib -- link_ tools_list_documents_the_configured_default_strategy read_only_tools_list_is_exactly_the_read_tools lean_ tags_match_ tools_related_amend_tests 2>&1 | tail -n 40

FROM source AS build
ARG CARGO_JOBS
RUN --mount=type=cache,id=uteke-cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=uteke-target-release,target=/src/uteke/target \
    cargo build --release -j "$CARGO_JOBS" -p uteke-cli -p uteke-server -p uteke-mcp \
 && mkdir -p /out \
 && cp target/release/uteke target/release/uteke-serve target/release/uteke-mcp /out/ \
 && cp deploy/guard-entrypoint.sh /out/memory-guard.sh

FROM ${UPSTREAM_IMAGE}
ARG UTEKE_REPO=https://github.com/debuggin/uteke.git
ARG UTEKE_COMMIT
LABEL org.opencontainers.image.title="uteke (fork build)" \
      org.opencontainers.image.source="${UTEKE_REPO}" \
      org.opencontainers.image.revision="${UTEKE_COMMIT}" \
      uteke.upstream="9e03c754cb038fcb5b0a093607afff2e7f09c111 (v0.24.2)"
COPY --from=build --chmod=0755 /out/uteke /out/uteke-serve /out/uteke-mcp /out/memory-guard.sh /usr/local/bin/
ENTRYPOINT ["/usr/local/bin/memory-guard.sh"]
