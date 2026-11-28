FROM golang:1.26-bookworm AS build
WORKDIR /src
COPY server/go.mod server/go.sum ./server/
RUN cd server && go mod download
COPY server/ ./server/
COPY Tangle_Dashboard.html LICENSE README.md ./
COPY poc/ ./poc/
COPY .dockerignore ./
COPY .github/workflows/build.yml ./.github/workflows/build.yml
RUN cd server && CGO_ENABLED=0 go build -trimpath -ldflags='-s -w' -o /tmp/tangle-server .
RUN tar -czf /tmp/tangle-source.tar.gz LICENSE README.md Tangle_Dashboard.html poc server .github/workflows/build.yml .dockerignore

FROM scratch
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/
COPY --from=build /tmp/tangle-server /usr/local/bin/tangle-server
COPY --from=build /tmp/tangle-source.tar.gz /app/tangle-source.tar.gz
COPY --from=build /src/Tangle_Dashboard.html /app/
COPY --from=build /src/poc/dashboard.js /app/poc/
ENV TANGLE_ASSETS=/app TANGLE_SOURCE_ARCHIVE=/app/tangle-source.tar.gz TANGLE_LISTEN=0.0.0.0:8080
USER 65532:65532
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/tangle-server"]
