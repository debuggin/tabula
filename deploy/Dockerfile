# syntax=docker/dockerfile:1
# The server, built from one commit of this repository. deploy/build.sh sends this file with no build context and
# names the commit; nothing is read from a local checkout.
#   source  the commit, fetched from TABULA_REPO
#   test    its tests (build.sh runs this stage first; a failure stops the build)
#   build   the program
#   final   the program, the two libraries that run models and the two models, each download pinned by its SHA-256

FROM rust:1-trixie@sha256:df62ac7989cb1de3fe91497ed50fdb5148534baafcb75bdabef0a5f7b965f7a2 AS source
ARG TABULA_REPO=https://github.com/debuggin/tabula.git
ARG TABULA_COMMIT
WORKDIR /src
RUN git init -q . \
 && git fetch -q --depth 1 "$TABULA_REPO" "$TABULA_COMMIT" \
 && git checkout -q FETCH_HEAD \
 && test "$(git rev-parse HEAD)" = "$TABULA_COMMIT"

# The cache keeps what other commits were built from. Cargo tells old from new by the times of the files, which are those of
# the fetch, so it can take the program of one commit for that of another. What is the server's own is therefore built anew
# each time; the libraries stay. A build has the cache to itself, or another could change the program before it is copied.
FROM source AS test
RUN --mount=type=cache,id=tabula-cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=tabula-target-test,target=/src/target,sharing=locked \
    cargo clean --locked -p tabula \
 && nice -n 10 cargo test --locked -j 4

FROM source AS build
RUN --mount=type=cache,id=tabula-cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=tabula-target-release,target=/src/target,sharing=locked \
    cargo clean --locked --release -p tabula \
 && nice -n 10 cargo build --locked --release -j 4 \
 && cp target/release/tabula /usr/local/bin/

FROM rust:1-trixie@sha256:df62ac7989cb1de3fe91497ed50fdb5148534baafcb75bdabef0a5f7b965f7a2 AS runtime
ADD --checksum=sha256:3a211fbea252c1e66290658f1b735b772056149f28321e71c308942cdb54b747 \
    https://github.com/microsoft/onnxruntime/releases/download/v1.24.4/onnxruntime-linux-x64-1.24.4.tgz /tmp/runtime.tgz
RUN tar -xzf /tmp/runtime.tgz -C /tmp && cp /tmp/onnxruntime-linux-x64-1.24.4/lib/libonnxruntime.so.1.24.4 /libonnxruntime.so

# The program that runs the decision model, with the libraries it loads. It picks the one made for the processor it runs on.
FROM rust:1-trixie@sha256:df62ac7989cb1de3fe91497ed50fdb5148534baafcb75bdabef0a5f7b965f7a2 AS llama
ADD --checksum=sha256:c88b424a2f51751706c078811b5927c11c2d7d22b720678470d06caf86cad8ac \
    https://github.com/ggml-org/llama.cpp/releases/download/b13721/llama-b13721-bin-ubuntu-x64.tar.gz /tmp/llama.tgz
RUN tar -xzf /tmp/llama.tgz -C /tmp && mkdir /llama && cd /tmp/llama-b13721 \
 && cp -P LICENSE llama-server libllama-server-impl.so libllama.so* libllama-common.so* libmtmd.so* libggml*.so* /llama/

FROM python:3.13-slim@sha256:8ecf205d1da0963036b80808e1d91b2a92c6eb305ecf9e663b5b4934e33d0f1f AS decision
RUN pip install --no-cache-dir gguf==0.19.0 numpy==2.5.5
ADD --checksum=sha256:d006bb664c707d8a1093708941523edfb1ae96e82b858dca798567042dbf55f4 \
    https://huggingface.co/sensenova/SenseNova-Decision-4B-GGUF-Q4/resolve/017e641316c3999ecac2ffcd88f678a0280994ce/SenseNova-Decision-4B-Q4_K_M.gguf /published.gguf
COPY --from=source /src/deploy/decision_model.py /
RUN python /decision_model.py /published.gguf /decision.gguf && chmod 0444 /decision.gguf \
 && echo "156ef1446740db9da99389489adad28737d6172174086625533831ae2c5ebbf0  /decision.gguf" | sha256sum -c

FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends libgomp1 libssl3t64 libstdc++6 && rm -rf /var/lib/apt/lists/* \
 && install -d -o 1000 -g 1000 /data && install -d /model
ADD --chmod=0444 --checksum=sha256:ad1dfee81a70f7944b9b9d1cc6e48075b832881cf33fab2f2b248be78f3f0043 \
    https://huggingface.co/onnx-community/embeddinggemma-300m-ONNX/resolve/main/onnx/model_q4.onnx /model/
ADD --chmod=0444 --checksum=sha256:599962c3143b040de2dd05e5975be3e9091dd067cacc6a8f7186e3203bab9e02 \
    https://huggingface.co/onnx-community/embeddinggemma-300m-ONNX/resolve/main/onnx/model_q4.onnx_data /model/
ADD --chmod=0444 --checksum=sha256:4dda02faaf32bc91031dc8c88457ac272b00c1016cc679757d1c441b248b9c47 \
    https://huggingface.co/onnx-community/embeddinggemma-300m-ONNX/resolve/main/tokenizer.json /model/
COPY --from=decision /decision.gguf /model/
COPY --from=llama /llama /usr/local/lib/llama
COPY --from=runtime /libonnxruntime.so /usr/local/lib/
COPY --from=build /usr/local/bin/tabula /usr/local/bin/
ARG TABULA_COMMIT
LABEL org.opencontainers.image.revision="${TABULA_COMMIT}"
ENV TABULA_STORE=/data/tabula.db TABULA_MODEL=/model TABULA_ONNX_RUNTIME=/usr/local/lib/libonnxruntime.so \
    TABULA_DECISION_MODEL=/model/decision.gguf TABULA_LLAMA_SERVER=/usr/local/lib/llama/llama-server TABULA_LISTEN=0.0.0.0:8767
USER 1000:1000
ENTRYPOINT ["/usr/local/bin/tabula"]
