FROM golang:1.26-bookworm AS build
WORKDIR /src
COPY server/go.mod server/go.sum ./server/
RUN cd server && go mod download
COPY server/ ./server/
COPY Tandem_Dashboard.html LICENSE README.md ./
COPY poc/ ./poc/
COPY site/share.jpg ./site/
COPY .dockerignore ./
# Named one by one: deploy/.env holds the database password and must never reach the image or /source.
COPY deploy/compose.yaml deploy/Caddyfile deploy/nginx.conf deploy/up.sh deploy/proxies.Dockerfile deploy/README.md ./deploy/
COPY deploy/cloudrun/cloudbuild.yaml deploy/cloudrun/deploy.sh deploy/cloudrun/admin.sh ./deploy/cloudrun/
COPY .github/workflows/build.yml ./.github/workflows/build.yml
RUN cd server && CGO_ENABLED=0 go build -trimpath -ldflags='-s -w' -o /tmp/tandem-server .
RUN tar -czf /tmp/tandem-source.tar.gz LICENSE README.md Tandem_Dashboard.html poc server site/share.jpg deploy .github/workflows/build.yml .dockerignore

FROM scratch
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/
COPY --from=build /tmp/tandem-server /usr/local/bin/tandem-server
COPY --from=build /tmp/tandem-source.tar.gz /app/tandem-source.tar.gz
COPY --from=build /src/Tandem_Dashboard.html /app/
COPY --from=build /src/poc/dashboard.js /app/poc/
COPY --from=build /src/site/share.jpg /app/site/
ENV TANDEM_ASSETS=/app TANDEM_SOURCE_ARCHIVE=/app/tandem-source.tar.gz TANDEM_LISTEN=0.0.0.0:8080
USER 65532:65532
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/tandem-server"]
