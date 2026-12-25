# Code Atlas (`catl`), built from one pinned commit with its own Cargo.lock.
# Build only through `dev/code-tools/run.sh atlas build`. No source of theirs is kept here.
# To update the pin, see README.md.

FROM buildpack-deps:bookworm-scm@sha256:f72a59dae9cb6862c944362ab93ec2d99cda8d2b8dbbabfb4b0b8a2ae832ebae AS source
ARG ATLAS_COMMIT=4811c4e890f4f184fa11f8092821e824614e943a
RUN --mount=type=secret,id=ca,required=false \
    if [ -s /run/secrets/ca ]; then export GIT_SSL_CAINFO=/run/secrets/ca; fi \
    && git init -q /src && cd /src \
    && git fetch -q --depth 1 https://github.com/shadow-library/code-atlas "$ATLAS_COMMIT" \
    && git checkout -q FETCH_HEAD \
    && test "$(git rev-parse HEAD)" = "$ATLAS_COMMIT"

FROM rust:1-slim-bookworm@sha256:47145dcd375f5f2a29b245a79009b5a341c6001cf42e9bff5f5e5ab9f4abf16a AS build
COPY --from=source /src /src
WORKDIR /src
# Three jobs, niced, so that a build of Jnana beside it keeps a core.
# RUSTUP_TOOLCHAIN: their rust-toolchain.toml says "stable", which would download an unpinned one.
RUN --mount=type=secret,id=ca,required=false \
    if [ -s /run/secrets/ca ]; then export CARGO_HTTP_CAINFO=/run/secrets/ca; fi \
    && export RUSTUP_TOOLCHAIN="$RUST_VERSION" \
    && nice cargo fetch --locked \
    && CARGO_BUILD_JOBS=3 nice cargo build --release --locked -p atlas-cli \
    && strip target/release/catl

FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c
COPY --from=build /src/target/release/catl /usr/local/bin/catl
# A new named volume takes its owner from the directory it is mounted on.
RUN useradd --uid 10001 --create-home dev && install -d -o dev -g dev /index /repo
USER dev
ENV CODE_ATLAS_HOME=/index \
    CODE_ATLAS_LSP_ENABLED=false \
    CODE_ATLAS_LSP_DOWNLOAD=false \
    CODE_ATLAS_SCIP_ENABLED=false
ENTRYPOINT ["catl"]
