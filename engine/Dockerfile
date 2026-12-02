# Build context is the repo root (see infra/docker-compose.yml): proto/ is read by lensym-proto/build.rs.
FROM rust:1.100.1-slim-trixie AS build
# Must stay "unknown" when unset: lib.rs only falls back to it if the var is absent.
ARG LENSYM_GIT_SHA=unknown
ENV LENSYM_GIT_SHA=$LENSYM_GIT_SHA
WORKDIR /src
COPY proto proto
COPY engine engine
WORKDIR /src/engine
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/engine/target \
    cargo build --release --locked -p lensym-server \
 && cp target/release/lensym-server /usr/local/bin/

FROM debian:trixie-slim
RUN useradd --system --uid 10001 lensym \
 && mkdir /results && chown lensym /results
COPY --from=build /usr/local/bin/lensym-server /usr/local/bin/lensym-server
USER lensym
ENV LENSYM_ENGINE_ADDR=0.0.0.0:50051 LENSYM_RESULTS_DIR=/results
EXPOSE 50051
ENTRYPOINT ["lensym-server"]
