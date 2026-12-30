// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::Context;
use clap::{Parser, Subcommand};
use sqlx::postgres::PgPoolOptions;
use std::net::SocketAddr;
use std::time::Duration;
use tandem_engine::Policy;
use tandem_server::journal::Journal;
use tandem_server::limits::ClientAddress;
use tandem_server::models::{Models, Source};
use tandem_server::{
    AppState, Config, MIGRATOR, accounts, app, checks, hackclub, reconcile, retention, webhooks,
};

const MODEL_REFRESH: Duration = Duration::from_secs(300);

/// Refreshes the model and says so only when what is in service changes.
async fn report_model(
    models: &Models,
    db: &sqlx::PgPool,
    before: Option<String>,
) -> Option<String> {
    match models.refresh(db).await {
        Ok(now) => {
            if now != before {
                tracing::info!(release = now.as_deref(), "model release in service");
            }
            now
        }
        Err(error) => {
            tracing::warn!(%error, "no model in service; shadow figures use the fallback");
            None
        }
    }
}

#[derive(Parser)]
#[command(
    name = "tandem-server",
    version,
    about = "Tandem's API server and worker"
)]
struct Cli {
    #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
    database_url: Option<String>,
    /// Database connections this process may hold. Keep every process's total under the database's own limit.
    #[arg(long, env = "TANDEM_DB_CONNECTIONS", default_value_t = 20, value_parser = clap::value_parser!(u32).range(2..))]
    db_connections: u32,
    /// Store every link of the evidence graph, not only its counts and digest. For study; it multiplies storage.
    #[arg(long, env = "TANDEM_KEEP_GRAPH_EDGES")]
    keep_graph_edges: bool,
    /// Seconds between replays of a member's whole history. In between, the published figure resumes from a
    /// checkpoint and the owner-only experiments wait. 0 replays everything on every change.
    #[arg(long, env = "TANDEM_FULL_REPLAY_SECONDS", default_value_t = 3600)]
    full_replay_seconds: u64,
    /// Keep the stored experiment up to date only for members who opened it in this many days. 0 keeps it for
    /// everyone, which costs several times the count itself.
    #[arg(long, env = "TANDEM_EXPERIMENT_DAYS", default_value_t = 14)]
    experiment_days: u64,
    /// Seconds new activity waits before its member is recounted, so several uploads cost one count. Reading that
    /// member's hours ends the wait. Longer takes more members per core and makes unread figures that much older.
    #[arg(long, env = "TANDEM_RECOUNT_SECONDS", default_value_t = 3, value_parser = clap::value_parser!(u64).range(3..=600))]
    recount_seconds: u64,
    /// Members recounted at once. Each needs a database connection and a processor core.
    #[arg(long, env = "TANDEM_WORKERS", default_value_t = 2, value_parser = clap::value_parser!(u32).range(1..=64))]
    workers: u32,
    /// Folder holding a signed model bundle. Its figures are experimental unless --official-model is set.
    #[arg(long, env = "TANDEM_MODEL_DIR", requires = "model_trust")]
    model_dir: Option<std::path::PathBuf>,
    /// JSON array of the public keys allowed to sign a model bundle.
    #[arg(long, env = "TANDEM_MODEL_TRUST")]
    model_trust: Option<std::path::PathBuf>,
    /// Accept a model trained on made-up data. Its figures say nothing about real work.
    #[arg(long, env = "TANDEM_MODEL_ALLOW_SYNTHETIC")]
    model_allow_synthetic: bool,
    /// Member ids (from /api/v1/me) the model may serve, comma separated. Required for a model learned from one
    /// person; without it any other model serves everyone.
    #[arg(long, env = "TANDEM_MODEL_MEMBERS", value_delimiter = ',')]
    model_members: Vec<uuid::Uuid>,
    /// Publish the model's estimate as the official figure (policy model-v1). Needs a model the release registry
    /// approved. The strict figure is still kept, and turning this off returns to it. Give it to the server, the
    /// worker and retention alike.
    #[arg(long, env = "TANDEM_OFFICIAL_MODEL", action = clap::ArgAction::Set, default_value_t = false)]
    official_model: bool,
    /// With --official-model, let a model trained on made-up data or one person's labels set the figure too. For
    /// trying the mechanism on this computer: ignored unless the origin is http://127.0.0.1.
    #[arg(long, env = "TANDEM_OFFICIAL_MODEL_UNAPPROVED", action = clap::ArgAction::Set, default_value_t = false)]
    official_model_unapproved: bool,
    /// Hack Club's public list of approved projects, so one that shipped before can only be sent as an update. Read
    /// every six hours once this server has a program. Empty leaves it unread.
    #[arg(
        long,
        env = "TANDEM_SHIPS_URL",
        default_value = "https://ships.hackclub.com/api/v1/ysws_entries"
    )]
    ships_url: String,
    /// Read the public GitHub repository of a project that is sent, to compare it with the time.
    #[arg(long, env = "TANDEM_CHECK_REPOSITORIES", action = clap::ArgAction::Set, default_value_t = true)]
    check_repositories: bool,
    /// A GitHub token for that, with no permissions at all. It raises GitHub's limit from 60 to 5,000 requests an
    /// hour, which is about 6 projects against 300. Never printed, logged or sent to a browser.
    #[arg(long, env = "TANDEM_GITHUB_TOKEN", hide_env_values = true)]
    github_token: Option<String>,
    #[command(subcommand)]
    command: Command,
}

/// Settings of the review checks, which the server and a separate worker share.
fn review_checks(
    config: &mut Config,
    ships: &str,
    repositories: bool,
    token: Option<&str>,
) -> anyhow::Result<()> {
    let ships = ships.trim();
    if !ships.is_empty() {
        anyhow::ensure!(
            ships.starts_with("https://"),
            "TANDEM_SHIPS_URL must be an https address, or empty"
        );
        config.ships_url = Some(ships.to_owned());
    }
    config.github = repositories.then(|| tandem_server::checks::github::Settings {
        api: "https://api.github.com".to_owned(),
        token: token
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .map(str::to_owned),
    });
    Ok(())
}

#[derive(Subcommand)]
enum Command {
    /// Turn a labelled dataset into feature rows for training, with the same projection serving uses. No database.
    ExportFeatures {
        /// Folder holding dataset.json.
        dataset: std::path::PathBuf,
        /// Where to write the rows (JSON lines).
        #[arg(long)]
        out: std::path::PathBuf,
    },
    /// Count one person's event file offline, as the server would, and print the figures. No database.
    Replay {
        /// Events as JSON lines, such as `crates/research/local_traces.py` writes.
        events: std::path::PathBuf,
        /// A signed model bundle to run as well. Its figures are experimental.
        #[arg(long, requires = "model_trust")]
        model_dir: Option<std::path::PathBuf>,
        #[arg(long)]
        model_trust: Option<std::path::PathBuf>,
        /// Labelled stretches (a JSON array of from_ms, to_ms, class) to judge each count against.
        #[arg(long)]
        labels: Option<std::path::PathBuf>,
        /// Read up to this instant (milliseconds) instead of two days past the last event.
        #[arg(long)]
        cutoff_ms: Option<i64>,
    },
    /// Serve the API. Runs a worker too unless --no-worker.
    Serve {
        #[arg(long, env = "TANDEM_ORIGIN", default_value = "http://127.0.0.1:8080")]
        origin: String,
        #[arg(long, env = "TANDEM_LISTEN", default_value = "127.0.0.1:8080")]
        listen: String,
        #[arg(long)]
        no_worker: bool,
        /// `forwarded` takes the client address from the last X-Forwarded-For entry. Only behind Caddy, Cloud
        /// Run or another proxy that appends it.
        #[arg(long, env = "TANDEM_CLIENT_ADDRESS", default_value = "peer", value_parser = ["peer", "forwarded"])]
        client_address: String,
        /// Requests one process answers each second, across everyone. A recorder at work uploads every 10 seconds.
        #[arg(long, env = "TANDEM_MAX_REQUESTS_PER_SECOND", default_value_t = 1000, value_parser = clap::value_parser!(u32).range(1..))]
        max_requests_per_second: u32,
        /// Return shared network upload reservations on durable acknowledgement.
        #[arg(long, env = "TANDEM_SHARED_UPLOADS")]
        shared_uploads: bool,
        /// Freeze scoped direct support and sample credited milliseconds on new pilot records.
        #[arg(long, env = "TANDEM_SCOPED_REVIEW_PILOT")]
        scoped_review_pilot: bool,
        /// Where the account deletion journal lives, on separate storage from the database and its backups: a folder,
        /// or gs://BUCKET/FOLDER on Cloud Storage. Restoring an older backup then deletes those accounts again.
        #[arg(long, env = "TANDEM_DELETION_JOURNAL")]
        deletion_journal: Option<String>,
        /// Folder holding the built dashboard (apps/dashboard/build).
        #[arg(long, env = "TANDEM_DASHBOARD")]
        dashboard: Option<std::path::PathBuf>,
        /// Client ID of a Hack Club Auth app. Sign in with Hack Club is on only when this and the secret are both set.
        #[arg(long, env = "TANDEM_HACKCLUB_CLIENT_ID")]
        hackclub_client_id: Option<String>,
        /// Client secret of that app. Never printed, logged or sent to a browser.
        #[arg(long, env = "TANDEM_HACKCLUB_CLIENT_SECRET", hide_env_values = true)]
        hackclub_client_secret: Option<String>,
        /// The Hack Club Auth issuer. Must be https.
        #[arg(
            long,
            env = "TANDEM_HACKCLUB_ISSUER",
            default_value = "https://auth.hackclub.com"
        )]
        hackclub_issuer: String,
        /// Where a new member's Slack display name is looked up, for their handle. Empty turns the lookup off.
        #[arg(
            long,
            env = "TANDEM_SLACK_PROFILES",
            default_value = "https://cachet.dunkirk.sh"
        )]
        slack_profiles: String,
        /// Handles allowed to read `/api/v1/ops/`, comma separated. Empty by default, which means nobody: an
        /// operator is added on purpose, and removing the name takes the access back at the next start.
        #[arg(long, env = "TANDEM_OPERATORS", default_value = "")]
        operators: String,
    },
    /// Recompute ledgers and send webhooks in a separate process.
    Worker {
        #[arg(long, env = "TANDEM_ORIGIN", default_value = "http://127.0.0.1:8080")]
        origin: String,
        /// Stop after this many seconds. A Cloud Run job uses it, so it doesn't stay up between runs.
        #[arg(long = "for")]
        for_seconds: Option<u64>,
    },
    /// Delete expired data once. The worker also does this hourly; use this on hosts that sleep between visits.
    Retention {
        #[arg(long, env = "TANDEM_ORIGIN", default_value = "http://127.0.0.1:8080")]
        origin: String,
    },
    /// Print the OpenAPI document. Needs no database.
    Openapi,
    /// Print how the made-up research examples have been answered, as counts. Small groups are left out.
    ResearchTallies,
    /// Create or update the database tables.
    Migrate,
    /// Print a one-time sign-in code that creates a new member.
    Invite {
        handle: String,
        /// Sign in a member who already has this handle. Members choose their own handles, so check who it is first.
        #[arg(long)]
        existing: bool,
    },
}

fn main() -> anyhow::Result<()> {
    tandem_server::memory::set_up();
    run()
}

#[tokio::main]
async fn run() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,sqlx=warn".into()),
        )
        .init();
    let cli = Cli::parse();
    if matches!(cli.command, Command::Openapi) {
        println!("{}", tandem_server::api().1.to_pretty_json()?);
        return Ok(());
    }
    if let Command::Replay {
        events,
        model_dir,
        model_trust,
        labels,
        cutoff_ms,
    } = &cli.command
    {
        let model = model_dir.as_deref().zip(model_trust.as_deref());
        let labels: Option<Vec<tandem_research::dataset::Label>> = labels
            .as_deref()
            .map(|path| -> anyhow::Result<_> { Ok(serde_json::from_slice(&std::fs::read(path)?)?) })
            .transpose()
            .context("cannot read the labels")?;
        let found = tandem_server::export::replay(events, model, labels.as_deref(), *cutoff_ms)?;
        println!("{}", serde_json::to_string_pretty(&found)?);
        return Ok(());
    }
    if let Command::ExportFeatures { dataset, out } = &cli.command {
        let rows = tandem_server::export::features(dataset, out)?;
        println!("{rows} rows written to {}", out.display());
        return Ok(());
    }
    let url = cli
        .database_url
        .context("set DATABASE_URL or pass --database-url")?;
    let db = PgPoolOptions::new()
        .max_connections(cli.db_connections)
        .acquire_timeout(Duration::from_secs(10))
        .connect(&url)
        .await
        .context("could not connect to the database")?;
    let models = cli
        .model_dir
        .clone()
        .zip(cli.model_trust.clone())
        .map(|(dir, trust)| {
            Models::from_source(Source {
                dir,
                trust,
                allow_synthetic: cli.model_allow_synthetic,
                members: cli.model_members.clone(),
            })
        })
        .unwrap_or_default();
    // Loaded before the first pass of whichever command counts.
    let loaded = match models.configured() {
        true => report_model(&models, &db, None).await,
        false => None,
    };
    let origin = match &cli.command {
        Command::Serve { origin, .. }
        | Command::Worker { origin, .. }
        | Command::Retention { origin } => Some(origin.as_str()),
        _ => None,
    };
    let unapproved = cli.official_model_unapproved
        && origin.is_some_and(|origin| origin.starts_with("http://127.0.0.1"));
    // A model that did not load keeps the policy, so a passing failure does not change what is measured. One that
    // did load and may not publish does change it, back to the rules.
    let refused = models
        .current()
        .is_some_and(|bundle| !bundle.representative() && !unapproved);
    if cli.official_model && refused {
        tracing::warn!("this model is not approved to set official figures; the rules count them");
    }
    let published = match cli.official_model && !refused {
        true => Policy::model(),
        false => Policy::published_strict(),
    };
    match cli.command {
        Command::Openapi | Command::ExportFeatures { .. } | Command::Replay { .. } => {
            unreachable!("handled before connecting")
        }
        Command::Migrate => MIGRATOR.run(&db).await.context("migration failed")?,
        Command::ResearchTallies => println!(
            "{}",
            serde_json::to_string_pretty(&tandem_server::research::tallies(&db).await?)?
        ),
        Command::Invite { handle, existing } => {
            let taken = accounts::exists(&db, &handle).await?;
            anyhow::ensure!(
                existing || !taken,
                "{handle} is already a member. Members choose their own handles, so check this is the person you mean, \
                 then run: invite --existing {handle}"
            );
            anyhow::ensure!(!existing || taken, "there's no member called {handle}");
            println!("{}", accounts::invite(&db, &handle).await?)
        }
        Command::Retention { origin } => {
            let mut config = Config::new(&origin, published.clone())?;
            config.unapproved_official = unapproved;
            config.keep_graph_edges = cli.keep_graph_edges;
            let mut state = AppState::new(db, config);
            state.models = models;
            let summary = retention::expire(&state, chrono::Utc::now().timestamp_millis()).await?;
            println!(
                "Deleted {} old events for {} members.",
                summary.events_deleted, summary.members
            );
        }
        Command::Worker {
            origin,
            for_seconds,
        } => {
            let mut config = Config::new(&origin, published.clone())?;
            config.unapproved_official = unapproved;
            config.keep_graph_edges = cli.keep_graph_edges;
            config.full_replay_every = Duration::from_secs(cli.full_replay_seconds);
            config.recount_after = Duration::from_secs(cli.recount_seconds);
            config.experiments_idle_after = (cli.experiment_days > 0)
                .then(|| Duration::from_secs(cli.experiment_days.saturating_mul(86_400)));
            review_checks(
                &mut config,
                &cli.ships_url,
                cli.check_repositories,
                cli.github_token.as_deref(),
            )?;
            let mut state = AppState::new(db, config);
            state.models = models;
            reconcile::queue_unpublished(&state).await?;
            let run = async {
                tokio::select! {
                    _ = reconcile::work_with(state.clone(), cli.workers) => {}
                    _ = webhooks::work(state.clone()) => {}
                    _ = checks::work(state) => {}
                    _ = tokio::signal::ctrl_c() => {}
                }
            };
            match for_seconds {
                // Cancelling drops the unfinished step, and its transaction rolls back, so it runs again next time.
                Some(seconds) => {
                    let _ = tokio::time::timeout(Duration::from_secs(seconds), run).await;
                }
                None => run.await,
            }
        }
        Command::Serve {
            origin,
            listen,
            no_worker,
            client_address,
            max_requests_per_second,
            shared_uploads,
            scoped_review_pilot,
            dashboard,
            deletion_journal,
            hackclub_client_id,
            hackclub_client_secret,
            hackclub_issuer,
            slack_profiles,
            operators,
        } => {
            MIGRATOR.run(&db).await.context("migration failed")?;
            let mut config = Config::new(&origin, published.clone())?;
            config.unapproved_official = unapproved;
            config.keep_graph_edges = cli.keep_graph_edges;
            config.full_replay_every = Duration::from_secs(cli.full_replay_seconds);
            config.recount_after = Duration::from_secs(cli.recount_seconds);
            config.experiments_idle_after = (cli.experiment_days > 0)
                .then(|| Duration::from_secs(cli.experiment_days.saturating_mul(86_400)));
            review_checks(
                &mut config,
                &cli.ships_url,
                cli.check_repositories,
                cli.github_token.as_deref(),
            )?;
            config.hackclub = hackclub::Settings::from_options(
                &hackclub_issuer,
                hackclub_client_id,
                hackclub_client_secret,
            )?
            .map(|settings| settings.with_profiles(&slack_profiles))
            .transpose()?;
            if let Some(dir) = &dashboard {
                anyhow::ensure!(
                    dir.join("200.html").is_file(),
                    "{} has no 200.html; build the dashboard first",
                    dir.display()
                );
            }
            config.dashboard = dashboard;
            // A handle is a slug, and a name that cannot be one is a typo rather than an operator. Better to
            // refuse to start than to run with an ops page nobody can reach.
            let mut handles = Vec::new();
            for handle in operators.split(',') {
                let handle = handle.trim().to_lowercase();
                if handle.is_empty() {
                    continue;
                }
                anyhow::ensure!(
                    handle
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                        && handle.len() >= 3
                        && handle.len() <= 32
                        && handle
                            .starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
                        && handle.ends_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit()),
                    "TANDEM_OPERATORS holds {handle}, which is not a handle shape Tandem accepts"
                );
                if !handles.contains(&handle) {
                    handles.push(handle);
                }
            }
            config.operators = handles;
            for handle in &config.operators {
                if !accounts::exists(&db, handle).await? {
                    tracing::warn!(
                        handle,
                        "TANDEM_OPERATORS names a handle with no account here, so it grants nothing"
                    );
                }
            }
            config.limits.total.per_second = f64::from(max_requests_per_second);
            config.limits.total.burst = (f64::from(max_requests_per_second) / 5.0).max(200.0);
            config.shared_uploads = shared_uploads;
            config.scoped_review_pilot = scoped_review_pilot;
            config.recompute_on_read = no_worker;
            if client_address == "forwarded" {
                config.client_address = ClientAddress::Forwarded;
            }
            if config.origin.starts_with("http://") && !listen.starts_with("127.0.0.1:") {
                anyhow::bail!("plain HTTP may only listen on 127.0.0.1");
            }
            let mut state = AppState::new(db.clone(), config);
            match &deletion_journal {
                Some(location) => {
                    let (journal, applied) = Journal::open_location(&db, location).await?;
                    if applied > 0 {
                        tracing::warn!(applied, "deleted accounts again from the deletion journal");
                    }
                    state.journal = Some(journal);
                }
                None => tracing::warn!(
                    "no deletion journal: restoring a backup would bring deleted accounts back"
                ),
            }
            state.models = models;
            // Loaded again on a timer so revocation and rotation take effect.
            if state.models.configured() {
                let (models, pool) = (state.models.clone(), db.clone());
                tokio::spawn(async move {
                    let mut loaded = loaded;
                    loop {
                        tokio::time::sleep(MODEL_REFRESH).await;
                        loaded = report_model(&models, &pool, loaded).await;
                    }
                });
            }
            reconcile::queue_unpublished(&state).await?;
            if !no_worker {
                tokio::spawn(reconcile::work_with(state.clone(), cli.workers));
                tokio::spawn(webhooks::work(state.clone()));
                tokio::spawn(checks::work(state.clone()));
            }
            tokio::spawn(state.revisions.clone().listen(db));
            let listener = tokio::net::TcpListener::bind(&listen).await?;
            tracing::info!(%listen, "Tandem API listening");
            axum::serve(
                listener,
                app(state).into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(async {
                let _ = tokio::signal::ctrl_c().await;
            })
            .await?;
        }
    }
    Ok(())
}
