# syntax=docker/dockerfile:1
# The server, built from one commit of this repository. deploy/build.sh sends this file with no build context and
# names the commit; nothing is read from a local checkout.
#   source  the commit, fetched from UTEKE_REPO
#   test    its tests (build.sh runs this stage first; a failure stops the build)
#   build   the program
#   final   the program, the ONNX Runtime library and the embedding model, each download pinned by its SHA-256

FROM rust:1-trixie@sha256:df62ac7989cb1de3fe91497ed50fdb5148534baafcb75bdabef0a5f7b965f7a2 AS source
ARG UTEKE_REPO=https://github.com/debuggin/tabula.git
ARG UTEKE_COMMIT
WORKDIR /src
RUN git init -q . \
 && git fetch -q --depth 1 "$UTEKE_REPO" "$UTEKE_COMMIT" \
 && git checkout -q FETCH_HEAD \
 && test "$(git rev-parse HEAD)" = "$UTEKE_COMMIT"

FROM source AS test
RUN --mount=type=cache,id=uteke-cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=uteke-target-test,target=/src/target \
    cargo test --locked -j 6

FROM source AS build
RUN --mount=type=cache,id=uteke-cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=uteke-target-release,target=/src/target \
    cargo build --locked --release -j 6 && cp target/release/uteke-serve /usr/local/bin/

FROM rust:1-trixie@sha256:df62ac7989cb1de3fe91497ed50fdb5148534baafcb75bdabef0a5f7b965f7a2 AS runtime
ADD --checksum=sha256:3a211fbea252c1e66290658f1b735b772056149f28321e71c308942cdb54b747 \
    https://github.com/microsoft/onnxruntime/releases/download/v1.24.4/onnxruntime-linux-x64-1.24.4.tgz /tmp/runtime.tgz
RUN tar -xzf /tmp/runtime.tgz -C /tmp && cp /tmp/onnxruntime-linux-x64-1.24.4/lib/libonnxruntime.so.1.24.4 /libonnxruntime.so

FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends libstdc++6 && rm -rf /var/lib/apt/lists/* \
 && install -d -o 1000 -g 1000 /data && install -d /model
ADD --chmod=0444 --checksum=sha256:ad1dfee81a70f7944b9b9d1cc6e48075b832881cf33fab2f2b248be78f3f0043 \
    https://huggingface.co/onnx-community/embeddinggemma-300m-ONNX/resolve/main/onnx/model_q4.onnx /model/
ADD --chmod=0444 --checksum=sha256:599962c3143b040de2dd05e5975be3e9091dd067cacc6a8f7186e3203bab9e02 \
    https://huggingface.co/onnx-community/embeddinggemma-300m-ONNX/resolve/main/onnx/model_q4.onnx_data /model/
ADD --chmod=0444 --checksum=sha256:4dda02faaf32bc91031dc8c88457ac272b00c1016cc679757d1c441b248b9c47 \
    https://huggingface.co/onnx-community/embeddinggemma-300m-ONNX/resolve/main/tokenizer.json /model/
COPY --from=runtime /libonnxruntime.so /usr/local/lib/
COPY --from=build /usr/local/bin/uteke-serve /usr/local/bin/
ARG UTEKE_COMMIT
LABEL org.opencontainers.image.revision="${UTEKE_COMMIT}"
ENV UTEKE_STORE=/data/uteke.db UTEKE_MODEL=/model UTEKE_ONNX_RUNTIME=/usr/local/lib/libonnxruntime.so UTEKE_LISTEN=0.0.0.0:8767
USER 1000:1000
ENTRYPOINT ["/usr/local/bin/uteke-serve"]
