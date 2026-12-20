# syntax=docker/dockerfile:1
#
# atelier — the Alpine container image, built from source.
# One static musl binary, a non-root account, and no runtime packages.
#
# CI builds and smoke-tests linux/amd64 on master pushes and all non-draft PRs.
# Docker builds for the host platform by default; pass --platform to choose
# another supported Linux architecture.
#
# Runs the stdio transport by default, so an MCP client can launch it with
#   docker run -i --rm --mount type=volume,src=atelier-data,dst=/data IMAGE
# Pass `--http 0.0.0.0:8765` for the streamable-HTTP transport at
#   http://<host>:8765/mcp
# The 0.0.0.0 listener requires a user-supplied ATELIER_HTTP_TOKEN. No token is
# embedded in the image.
# Persist documents by mounting a volume at /data (ATELIER_HOME).

# ---- build -------------------------------------------------------------------
FROM rust:1.100.1-alpine3.22 AS build
# musl is the default target here, so the binary is fully static — no package
# installs at all (the default build links no openssl, no C deps).
WORKDIR /src
COPY Cargo.toml Cargo.lock rust-toolchain.toml LICENSE ./
COPY crates/ crates/
COPY docs/examples/coin.adsl docs/examples/spark.json docs/examples/game.toml docs/examples/
COPY showcase/replays/opus-5.5-xhigh/ showcase/replays/opus-5.5-xhigh/
COPY showcase/projects/the-saffron-line/the-saffron-line.json showcase/projects/the-saffron-line/
COPY showcase/projects/sprig/rooftop.json showcase/projects/sprig/
# Only an explicitly requested build includes voxel tools and their guide.
ARG ATELIER_FEATURES=""
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    cargo build --release --locked -p atelier --features "$ATELIER_FEATURES"

# ---- runtime -----------------------------------------------------------------
FROM alpine:3.25
LABEL org.opencontainers.image.title="atelier" \
      org.opencontainers.image.description="Offline, headless pixel-art editor for CLI and MCP workflows" \
      org.opencontainers.image.licenses="MIT" \
      org.opencontainers.image.source="https://github.com/marmikshah/atelier" \
      io.modelcontextprotocol.server.name="io.github.marmikshah/atelier"
# Non-root, unprivileged; documents live in a mounted volume it owns.
RUN addgroup -S atelier \
 && adduser -S -u 10001 -G atelier atelier \
 && mkdir -p /data \
 && chown atelier:atelier /data
COPY --from=build /src/target/release/atelier /usr/local/bin/atelier
COPY --from=build /src/LICENSE /usr/share/licenses/atelier/LICENSE
USER atelier
ENV ATELIER_HOME=/data
VOLUME ["/data"]
EXPOSE 8765
ENTRYPOINT ["atelier"]
