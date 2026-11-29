# SPDX-License-Identifier: AGPL-3.0-only
# The front servers, with their settings built in. Mounting these files from the host fails on
# SELinux systems such as Fedora and Red Hat, so they are copied into the images instead.
FROM nginx:1.28-alpine AS ingress
COPY deploy/nginx.conf /etc/nginx/nginx.conf

# The landing page alone, for Cloud Run, which provides HTTPS itself.
FROM caddy:2-alpine AS site
COPY site /srv/site
CMD ["caddy", "file-server", "--root", "/srv/site", "--listen", ":8080"]

FROM caddy:2-alpine AS web
COPY deploy/Caddyfile /etc/caddy/Caddyfile
COPY site /srv/site
