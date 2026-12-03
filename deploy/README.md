# Host Tandem

[Back to the README](../README.md)

One command puts the landing page and the account service online. Google Cloud Run is the main way. Any Linux server with Docker also works.

For the Rust service, see the [Tandem v3 Cloud Run guide](cloudrun-v3/README.md).

> [!IMPORTANT]
> Tandem is a pilot. Use synthetic accounts and activity until its data policy, age and privacy safeguards, capacity and reviewer procedures are approved.

## Google Cloud Run

### Free trial first

> [!WARNING]
> Check the billing account in the [Billing console](https://console.cloud.google.com/billing) before you deploy. Google doesn't charge a [free trial](https://cloud.google.com/signup-faqs) account unless you upgrade it. When its $300 credit or 90 days run out, Google stops your resources. A paid account charges your card for anything its credits don't cover. Google's command-line tools can't tell the two apart, so the script asks you to confirm before it creates anything.

| Cost | What to expect |
| --- | --- |
| Cloud Run | The services sleep when idle, so a small pilot should stay within [Cloud Run's free tier](https://cloud.google.com/run/pricing) |
| Database | A small Cloud SQL database is roughly $10 a month while it exists. [Check the price](https://cloud.google.com/sql/pricing). With a free PostgreSQL host such as [Neon](https://neon.com/docs/introduction/plans), there's no Cloud SQL at all |

### What it creates

| Part | Job |
| --- | --- |
| `tandem` service | The account service. It sleeps between visits, so the first request after a quiet spell is slower |
| `tandem-site` service | The landing page |
| `tandem-retention` job | Runs data retention every hour, started by Cloud Scheduler |
| `tandem-admin` job | Makes sign-in codes, adds reviewers and finishes restores |
| `tandem-db` | A small Cloud SQL for PostgreSQL 17 database with daily backups. Skipped when you bring your own database |
| `tandem-deletions-NUMBER` bucket | The account deletion journal. The service can add and read records but not delete them |
| Secret and service account | The database address and password, and the permissions the service runs with |

The script also stops Cloud Run from writing request logs for Tandem, because Tandem's data policy rules them out. The service applies the same request limits as the [tested proxy setup](../docs/self-hosting.md#deploy-the-https-ingress): 20 sign-in or pairing requests a second per visitor, with short bursts, and 1,000 requests a second in all.

### Deploy

You need a Google Cloud project with billing turned on, and the [gcloud CLI](https://cloud.google.com/sdk/docs/install) signed in with `gcloud auth login`. [Google Cloud Shell](https://shell.cloud.google.com) already has both.

```sh
./deploy/cloudrun/deploy.sh YOUR-PROJECT-ID us-central1
```

To use your own PostgreSQL database, give its connection string on the first run. Use the direct address rather than a pooled one:

```sh
DATABASE_URL='postgres://USER:PASSWORD@HOST/tandem?sslmode=require' ./deploy/cloudrun/deploy.sh YOUR-PROJECT-ID us-central1
```

The script saves it in Secret Manager. Before creating anything, it asks you to type `free trial`. It then builds the images with Cloud Build and deploys everything. When it finishes, it checks that the account service answers and prints both addresses. The first run takes several minutes. Run it again to update; it creates only what is missing and doesn't ask again.

If the build stops with a permissions error on a new project, give the default build account the Cloud Build builder role, as described in [Google's guide](https://cloud.google.com/build/docs/cloud-build-service-account-updates), and run the script again.

To stop the database costs, delete it with `gcloud sql instances delete tandem-db`. This deletes the data too, so back it up first.

### Accounts

```sh
./deploy/cloudrun/admin.sh YOUR-PROJECT-ID us-central1 invite alice
./deploy/cloudrun/admin.sh YOUR-PROJECT-ID us-central1 reviewer alice
```

`invite` prints a sign-in code that works once, for 15 minutes. The code passes through the project's logs, so only give log access to people you'd trust with sign-ins. Open the account address and enter it. To connect a recorder, create a pairing code under **Devices** in the account settings and paste it into **Account sync** on the recorder's dashboard.

### Your own domain

With `DOMAIN` set, the landing page goes to that hostname and accounts go to `app.` in front of it. For example, `DOMAIN=tandem.example.com` gives `tandem.example.com` and `app.tandem.example.com`.

1. Verify the base domain with Google once: `gcloud domains verify example.com`. It opens Search Console, which gives you a TXT record to add at your DNS provider.
2. Deploy with the setting:

   ```sh
   DOMAIN=tandem.example.com ./deploy/cloudrun/deploy.sh YOUR-PROJECT-ID us-central1
   ```

3. The script prints the DNS records for both hostnames. Add them at your DNS provider. Google then issues HTTPS certificates, which takes from a few minutes to a day. If your provider has a wildcard record, these specific records take priority over it.

Later runs keep your domain without the setting. Cloud Run domain mapping is a [preview feature](https://cloud.google.com/run/docs/mapping-custom-domains) in selected regions, including `us-central1`, and Google doesn't recommend it for production yet. A load balancer is the production alternative. It costs more, and it adds its own address to each request, so check the sign-in limit again behind it.

### Restore

These steps are for Cloud SQL, which keeps daily backups. With your own database, use its restore tools in their place. The deletion journal lives apart from the backups, so a restored database can delete again the accounts deleted since the backup.

```sh
gcloud run services update tandem --region=us-central1 --ingress=internal    # close the service to the internet
gcloud sql backups list --instance=tandem-db
gcloud sql backups restore BACKUP_ID --restore-instance=tandem-db
./deploy/cloudrun/admin.sh YOUR-PROJECT-ID us-central1 prepare-restore
gcloud run services update tandem --region=us-central1 --ingress=all
```

Follow the [restore rules](../docs/self-hosting.md#restore-the-hosted-database), and practise a restore before you rely on it.

## Any server with Docker

On a server such as a Compute Engine VM, point two hostnames at it, open ports 80 and 443, and run:

```sh
sudo apt-get update && sudo apt-get install -y docker.io docker-compose-v2 git   # Ubuntu 24.04
git clone https://github.com/fazin-ahamed/tandem.git
cd tandem
sudo ./deploy/up.sh app.example.com example.com
```

Give the account hostname first, then the landing page hostname. The script writes them to `deploy/.env` with a random database password. Caddy gets HTTPS certificates once DNS points at the server, nginx applies the request limits, and neither writes request logs. Keep a private copy of `deploy/.env`.

| Task | Command |
| --- | --- |
| Sign-in code | `sudo docker compose -f deploy/compose.yaml exec app /usr/local/bin/tandem-server invite alice` |
| Add a reviewer | `sudo docker compose -f deploy/compose.yaml exec app /usr/local/bin/tandem-server reviewer alice` |
| Update | `git pull && sudo ./deploy/up.sh` |
| Back up the database | `sudo docker compose -f deploy/compose.yaml exec -T db pg_dump -U tandem -Fc tandem > tandem.dump` |
| Back up the deletion journal | `sudo docker compose -f deploy/compose.yaml cp app:/var/lib/tandem/deletions ./deletions-backup` |
| Stop, keeping data | `sudo docker compose -f deploy/compose.yaml down` |

To restore, follow the [restore rules](../docs/self-hosting.md#restore-the-hosted-database). Keep `web`, `ingress` and `app` stopped while you restore the database, then run `sudo docker compose -f deploy/compose.yaml run --rm app prepare-restore` before starting them again.
