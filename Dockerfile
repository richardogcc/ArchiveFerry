FROM rust:1.96.0-bookworm@sha256:5e2214abe154fe26e39f64488952e5c991eeed1d6d6da7cc8381ae83927f0cfc AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo build --locked --release -p archiveferry -p archiveferry-server

FROM node:24-bookworm-slim AS web-build
WORKDIR /web
COPY apps/web/package.json apps/web/package-lock.json* ./
RUN npm ci || npm install
COPY apps/web ./
RUN npm run build

FROM debian:bookworm-slim@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e AS web
COPY --from=build /src/target/release/archiveferry /usr/local/bin/archiveferry
COPY --from=build /src/target/release/archiveferry-server /usr/local/bin/archiveferry-server
COPY --from=web-build /web/dist /usr/local/share/archiveferry/web
USER 65532:65532
EXPOSE 8787
HEALTHCHECK --interval=30s --timeout=5s --start-period=5s --retries=3 \
  CMD ["archiveferry", "doctor"]
ENTRYPOINT ["archiveferry-server"]
CMD ["--bind", "127.0.0.1:8787", "--allow-root", "/imports", "--allow-root", "/destination", "--allow-root", "/state", "--state-root", "/state", "--static-dir", "/usr/local/share/archiveferry/web"]

FROM debian:bookworm-slim@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e AS cli
COPY --from=build /src/target/release/archiveferry /usr/local/bin/archiveferry
USER 65532:65532
HEALTHCHECK --interval=60s --timeout=5s --retries=1 CMD ["archiveferry", "doctor"]
ENTRYPOINT ["archiveferry"]
CMD ["doctor"]
