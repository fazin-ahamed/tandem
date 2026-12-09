# SPDX-License-Identifier: AGPL-3.0-only
# The Rust API server with the built dashboard. Build from the repository root:
#   docker build -f deploy/v3/Dockerfile -t tandem-v3 .
FROM node:22-bookworm-slim AS dashboard
WORKDIR /app
RUN corepack enable
COPY apps/dashboard/package.json apps/dashboard/pnpm-lock.yaml ./
RUN pnpm install --frozen-lockfile
COPY apps/dashboard ./
RUN pnpm build

FROM rust:1.99-bookworm AS server
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY migrations migrations
COPY policies policies
RUN cargo build --release --locked -p tandem-server

FROM debian:bookworm-slim
# Webhooks verify receivers against the system certificate store.
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/* \
    && install -d -o 65532 -g 65532 /var/lib/tandem/journal
COPY --from=server /src/target/release/tandem-server /usr/local/bin/tandem-server
COPY --from=dashboard /app/build /usr/share/tandem/dashboard
# Signed model bundles and the public keys that check them. Unused unless TANDEM_MODEL_DIR points at one.
COPY models /usr/share/tandem/models
# The source for this build, as the AGPL requires of a network service.
COPY LICENSE THIRD_PARTY_NOTICES.md /usr/share/doc/tandem/
USER 65532:65532
ENV TANDEM_LISTEN=0.0.0.0:8080 TANDEM_DASHBOARD=/usr/share/tandem/dashboard
EXPOSE 8080
ENTRYPOINT ["tandem-server"]
CMD ["serve"]
