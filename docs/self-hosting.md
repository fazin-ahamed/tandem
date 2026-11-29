# Account sync, review and hosting

[Back to the README](../README.md)

To put the service online, start with [deploy/README.md](../deploy/README.md). It sets up everything on this page with one command. The sections below cover running it by hand.

> [!IMPORTANT]
> Use synthetic accounts and activity until the pilot's data policy, age and privacy safeguards, service capacity, and reviewer procedures are approved. Hosted deployments need a private database, monitored retention, and verified backups before accepting real submissions. [Delivery roadmap](../ROADMAP.md) · [Open work](../TODO.md)

## Try account sync and review

1. Run a disposable PostgreSQL 17 instance with a private password. Set `DATABASE_URL` in your terminal. For example, a test instance on Linux or macOS can be started with Docker.

   ```sh
   export POSTGRES_PASSWORD="$(python -c 'import secrets; print(secrets.token_hex(24))')"
   docker run --rm --name tandem-dev-db -p 127.0.0.1:5432:5432 -e POSTGRES_PASSWORD postgres:17-alpine
   ```

   Set `DATABASE_URL` in the terminal used for the app. Use the same password as the fixture and keep the database bound to loopback.

2. Build the server with Go 1.26 and issue two one-time login codes. Use a private directory outside the database for account deletion markers. Run the commands below from the project root. Each code expires after 15 minutes.

   ```sh
   export DATABASE_URL='postgres://postgres:YOUR_FIXTURE_PASSWORD@127.0.0.1:5432/postgres?sslmode=disable'
   mkdir -m 700 tandem-deletion-journal
   export TANDEM_DELETION_DIR="$PWD/tandem-deletion-journal"
   (cd server && go build -o ../tandem-server .)
   ./tandem-server invite demo-builder
   ./tandem-server invite demo-reviewer
   ./tandem-server reviewer demo-reviewer
   ./tandem-server
   ```

3. Open `http://127.0.0.1:8080`, sign in as the builder, and add a project under **Settings**. In **Devices**, enter a device name and create a pairing code. Open **Account sync** in your private recorder dashboard, paste the code, and load your projects. Choose which folders to map and enable sync. Check **Include up to 30 days of retained time** if you want to sync past activity.

   The server receives project IDs, whole-second intervals, and an editor support flag. It merges matching records from multiple devices and excludes conflicting overlaps. **Account sync** shows queued days and the last successful upload. The recorder retries interrupted uploads automatically. If the device clock moves behind saved activity, uploads wait until it catches up. Use **Sync now** to retry after reconnecting. If the server rejects the device key, disconnect and pair again. Choose whether to include retained time when you pair again.

   Stop uploads with **Disconnect recorder** locally or **Revoke** in account settings. Previously synced data follows account retention and deletion. To change the selected projects, disconnect, revoke the old device in account settings, and create a new code.

4. Open **Submissions**, choose a project and UTC date range, and freeze the claim. The frozen ledger shows how much time had editor support and how much was sampled. Open **How samples were picked** to check the recorded draws for a new claim, or **Other ranges** to inspect the rest of the ledger. If you supplied an exact commit link, use **Check public commit** to have Tandem look up its SHA and committer date on GitHub. The check sends the linked repository and SHA to GitHub. Tandem stores the date recorded in Git and the time of the check. The reviewer uses the actual change and the rest of the evidence to assess eligibility.

   In **Work context**, you can disclose AI use, including browser or cloud tools Tandem may have missed. Use **Add context for review** to explain quiet work or an unsupported workflow. The server saves your note in the private draft. The named reviewer can read it after you share. Neither field changes the hours in the ledger.

   On a paired recorder, open **Submission evidence** in your private dashboard, choose **Show open claims**, preview what it would send ([problem loops](productive-struggle.md), sampled window counts and, if you tick them, unattended runs), then choose **Send to claim**. To move packets by hand instead, open **Paste packets by hand instead** on the claim, download the request, choose **Use a request file instead** in the recorder, and paste the packet back. You can also prepare it with `tandem --state STATE_FOLDER evidence REQUEST.json`. The seconds show editor support, inferred time, and overlap with an observed agent run on this recorder. The packet includes only window totals. The named reviewer sees it after you share the current preview, can select eligible ranges, and records a reason. You can withdraw access at any time. For older recorders, download the version 1 request from the submission.

5. After a decision, use **Request an appeal** to save a private note. The pilot lets the builder enter the handle of a different reviewer already approved by the operator. Use **Share appeal** to grant access to the frozen ledger, attached evidence, first decision, and appeal note for up to seven days. The independent reviewer can uphold or change the approved ranges. The builder can withdraw appeal access and read both decisions. The original submission retention limit still applies.

## Deploy the HTTPS ingress

Use [the bundled Nginx configuration](../server/ingress.conf) with the private app container on the same Docker network. Give the app the network alias `app`. Mount the config at `/etc/nginx/nginx.conf` and mount certificate files `tls.crt` and `tls.key` from your certificate manager at `/etc/nginx/tandem`, both read-only. Mount `/var/cache/nginx` as a 64 MiB tmpfs for temporary request buffers. Publish host port 443 to proxy port 8443. Reload Nginx after certificate renewal or app container replacement. Keep health and aggregate error monitoring at the edge and check the Go service logs for retention or recovery errors.

The tested starting limits are 1,000 requests per second across one proxy and 20 per second per source IP across sign-in and pairing, with short bursts allowed. Excess requests get HTTP 429. Check sign-in and pairing from a shared school network during staging. Client IP limits use the immediate network peer. If a load balancer sits in front, configure trusted client IP forwarding and repeat the limits test. Request-level logging is disabled in the proxy. Apply the same data policy to any upstream load balancer.

## Restore the hosted database

Keep the deletion journal on persistent storage distinct from PostgreSQL. Back it up independently and preserve every marker. Each marker is an empty file named for a random account UUID. Take your first recoverable PostgreSQL backup after the service binds the journal. Keep database backups encrypted and expire them under your retention policy.

1. Keep the service and proxy offline. Restore PostgreSQL into a private database. Mount the latest deletion journal from the same deployment. The journal must include deletions made after the database backup.
2. Point `DATABASE_URL` at the restored database and `TANDEM_DELETION_DIR` at the journal. Run `./tandem-server prepare-restore` or run the service image with `prepare-restore` as its argument. Fix any error before proceeding. The command replays account deletions, clears browser sessions and login and pairing codes, revokes device keys and reviewer grants, and makes restored profiles private.
3. Start the service and verify access before reopening the proxy. Issue new login codes and device keys. Builders can republish their profiles. Reconcile program awards issued after the backup before resuming approvals.
