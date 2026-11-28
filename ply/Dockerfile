# SPDX-License-Identifier: AGPL-3.0-only
FROM fedora:44 AS build
RUN dnf -y install rust cargo gcc glibc-static perl-FindBin perl-IPC-Cmd perl-Params-Check perl-Locale-Maketext-Simple perl-lib perl-File-Compare perl-File-Copy perl-File-Temp perl-Text-Template perl-Time-Piece && dnf clean all
WORKDIR /src
COPY ply/Cargo.toml ply/Cargo.lock ./
COPY ply/src ./src
COPY ply/schema.sql ./schema.sql
ARG SOURCE_DATE_EPOCH=1795737600
ENV SOURCE_DATE_EPOCH=$SOURCE_DATE_EPOCH CARGO_INCREMENTAL=0 CARGO_NET_RETRY=0
RUN cargo rustc --release --locked --bin ply --target x86_64-unknown-linux-gnu -- -C target-feature=+crt-static -C strip=symbols

FROM scratch
COPY --from=build /src/target/x86_64-unknown-linux-gnu/release/ply /ply
COPY ply/schema.sql /schema.sql
USER 65532:65532
ENTRYPOINT ["/ply"]
