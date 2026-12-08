// SPDX-License-Identifier: AGPL-3.0-only
//! Four commands. `concurrent` seeds many builders and measures them uploading at once. `plan` is arithmetic on the load model and starts nothing. `run` provisions members through the
//! real routes, sends the model's load at a stated scale, and writes what it measured. `cost` prices a run
//! against a price list the operator supplied, and refuses a total it cannot cite.

mod concurrent;
mod cost;
mod load;
mod measure;
mod model;
mod report;
mod server;

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "tandem-loadtest",
    about = "Drive Tandem at the reference load model and write down what it costs.",
    version
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// The load model at one scale, as arithmetic only: no server, no database, no requests.
    Plan(PlanArgs),
    /// Start the real server binary on a throwaway database, drive it, and write the run's files.
    Run(RunArgs),
    /// Many builders at once: seed them into a throwaway database and upload at the recorder's cadence.
    Concurrent(concurrent::ConcurrentArgs),
    /// Price one month from a run's usage file and a price list.
    Cost(CostArgs),
}

#[derive(Args)]
struct PlanArgs {
    /// Fraction of the reference month this run would stand for.
    #[arg(long, default_value_t = 0.01)]
    scale: f64,
    /// 1, 2 or 4: the agent-heavy variants from Addendum 11.
    #[arg(long, default_value_t = 1)]
    variant: u64,
    /// The plan as JSON instead of a table.
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct RunArgs {
    /// The tandem-server binary to drive. Defaults to the workspace's build.
    #[arg(long)]
    server_bin: Option<PathBuf>,
    /// PostgreSQL to create the run's database on. Defaults to TANDEM_TEST_DATABASE_URL, then DATABASE_URL.
    #[arg(long, env = "TANDEM_LOADTEST_DATABASE_URL")]
    database_url: Option<String>,
    #[arg(long, default_value_t = 0.01)]
    scale: f64,
    #[arg(long, default_value_t = 1)]
    variant: u64,
    #[arg(long, default_value_t = 20_261_206)]
    seed: u64,
    /// Days of history to replay, out of the model's 30.
    #[arg(long, default_value_t = 29)]
    backfill_days: i64,
    #[arg(long, default_value_t = 200.0)]
    backfill_requests_per_second: f64,
    #[arg(long, default_value_t = 60.0)]
    steady_seconds: f64,
    #[arg(long, default_value_t = 40.0)]
    peak_seconds: f64,
    #[arg(long, default_value_t = 8.0)]
    ceiling_seconds: f64,
    /// How long to wait for the reconcile queue to empty after the replay. 0 skips the wait.
    #[arg(long, default_value_t = 180.0)]
    drain_seconds: f64,
    #[arg(long, default_value_t = 8)]
    readers: usize,
    #[arg(long, default_value_t = 25)]
    reads_each: usize,
    #[arg(long, default_value_t = 8)]
    watch_streams: usize,
    #[arg(long, default_value_t = 30.0)]
    lag_timeout_seconds: f64,
    /// One watched stream in this many sends through the WakaTime route. 0 turns it off.
    #[arg(long, default_value_t = 4)]
    compat_share: u64,
    /// Paired devices per member, which is how a peak reaches its stream count at a small population.
    #[arg(long, default_value_t = 40)]
    max_devices_per_member: u64,
    /// Stop the run after this many seconds.
    #[arg(long, default_value_t = 1500.0)]
    deadline_seconds: f64,
    /// A command that dumps the run's database, with `{url}` where the URL goes, for the backup figure.
    #[arg(long)]
    dump_command: Option<String>,
    /// Append the server's own log here, so a refusal in the report can be looked up instead of guessed at.
    #[arg(long)]
    server_log: Option<PathBuf>,
    /// Where the run's JSON and summary go.
    #[arg(long, default_value = "loadtest-runs")]
    out: PathBuf,
    /// A price list to price the run with. Without it the month is reported unpriced.
    #[arg(long)]
    prices: Option<PathBuf>,
    /// Invoice numbers, the only thing that can make a cost claim verified.
    #[arg(long)]
    invoices: Option<PathBuf>,
    /// Threads for the driver itself, which compete with the server for the machine.
    #[arg(long, default_value_t = 4)]
    workers: usize,
    /// Leave the run's database and server up afterwards, and print how to reach them.
    #[arg(long)]
    keep: bool,
}

#[derive(Args)]
struct CostArgs {
    /// The run to read usage from: its JSON, which carries the measured numbers and their basis.
    #[arg(long)]
    from: PathBuf,
    /// The price list. Every number in it must be a published price the operator can cite.
    #[arg(long)]
    prices: PathBuf,
    /// Invoice numbers from the hosting provider.
    #[arg(long)]
    invoices: Option<PathBuf>,
}

fn main() -> Result<()> {
    // reqwest is built with `rustls-no-provider`, so the process picks the ring provider the server uses.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let cli = Cli::parse();
    match cli.command {
        // These two start nothing, so a plan and a price check work on a machine with no PostgreSQL.
        Command::Plan(args) => plan(args),
        Command::Cost(args) => cost(args),
        Command::Concurrent(args) => tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .context("cannot build the driver's runtime")?
            .block_on(concurrent::run(args)),
        Command::Run(args) => {
            let workers = args.workers.clamp(1, 32);
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(workers)
                .enable_all()
                .build()
                .context("cannot build the driver's runtime")?
                .block_on(run(args))
        }
    }
}

fn plan(args: PlanArgs) -> Result<()> {
    if !(0.0..=1.0).contains(&args.scale) {
        bail!("--scale is a fraction of the reference month, from above zero to 1");
    }
    if !matches!(args.variant, 1 | 2 | 4) {
        bail!("--variant is 1, 2 or 4: the agent-heavy variants Addendum 11 asks for");
    }
    let plan = model::plan(args.scale, args.variant);
    if args.json {
        println!("{}", serde_json::to_string_pretty(&plan)?);
        return Ok(());
    }
    let reference = plan.reference;
    println!(
        "reference month, variant {}x: {} members, {} tracked hours, {} events, {} uploads, {} heartbeats",
        args.variant,
        reference.members,
        reference.tracked_hours,
        reference.events,
        reference.uploads,
        reference.heartbeats
    );
    println!(
        "  average rate: {:.2} uploads/s, {:.2} events/s, {:.2} heartbeats/s, from {} events an hour per member",
        reference.average.uploads_per_second,
        reference.average.events_per_second,
        reference.average.heartbeats_per_second,
        model::events_per_hour(args.variant)
    );
    println!(
        "  section 18.1's own arithmetic: {} records from {} events an hour, so this model's {}x is {:.2} that \
         count (heartbeats alone match: {})",
        model::SPEC_RECORDS,
        model::SPEC_EVENTS_PER_HOUR,
        args.variant,
        reference.events as f64 / model::SPEC_RECORDS as f64,
        model::REFERENCE_HEARTBEATS
    );
    for peak in &plan.peaks {
        println!(
            "  {}x peak: {:.1} uploads/s, {:.1} events/s, {:.1} heartbeats/s",
            peak.factor,
            peak.rate.uploads_per_second,
            peak.rate.events_per_second,
            peak.rate.heartbeats_per_second
        );
    }
    println!(
        "at scale {}: {} members, {:.0} tracked hours, {} events, {} uploads ({} a member stands in for)",
        plan.scale,
        plan.members,
        plan.tracked_hours,
        plan.events,
        plan.uploads,
        plan.population_shortfall as i64
    );
    println!(
        "  average rate to hold: {:.3} uploads/s, {:.3} events/s",
        plan.average.uploads_per_second, plan.average.events_per_second
    );
    println!(
        "  one device uploads every {:.0} s and a batch holds at most {} events and {} KiB",
        model::UPLOAD_EVERY_MS as f64 / 1000.0,
        model::MAX_BATCH_EVENTS,
        model::MAX_BATCH_BYTES / 1024
    );
    println!("\nevents an hour per member, variant {}x:", args.variant);
    for (kind, per_hour, why) in model::rate_notes() {
        println!("  {:<28} {:>4}  {why}", kind, per_hour);
    }
    println!(
        "\na run is not the reference month: {} of its members are provisioned per reference member, and every \
         total in its report is labelled extrapolated",
        plan.scale
    );
    Ok(())
}

fn cost(args: CostArgs) -> Result<()> {
    let usage = report::read_usage(&args.from)?;
    let prices = cost::Prices::load(Some(&args.prices))
        .with_context(|| format!("cannot read the price list {}", args.prices.display()))?;
    let invoices = match &args.invoices {
        Some(path) => cost::Invoices::load(Some(path))
            .with_context(|| format!("cannot read the invoices {}", path.display()))?,
        None => cost::Invoices::default(),
    };
    let model = cost::monthly_cost(&prices, &usage, &invoices, "from the run file");
    println!("{}", serde_json::to_string_pretty(&model)?);
    println!("{}", model.claim());
    Ok(())
}

async fn run(args: RunArgs) -> Result<()> {
    if !(0.0..=1.0).contains(&args.scale) {
        bail!("--scale is a fraction of the reference month, from above zero to 1");
    }
    if !matches!(args.variant, 1 | 2 | 4) {
        bail!("--variant is 1, 2 or 4: the agent-heavy variants Addendum 11 asks for");
    }
    let binary = server::server_binary(args.server_bin.as_deref())?;
    let admin = match &args.database_url {
        Some(url) => url.clone(),
        None => server::admin_url()?,
    };
    // `lt_2x_01000`: variant and scale, so two runs cannot land on the same database by accident.
    let name = format!(
        "lt_{}x_{:05}",
        args.variant,
        (args.scale * 100_000.0).round() as i64
    );
    let mut started = server::Server::start(
        &binary,
        &admin,
        &name,
        args.keep,
        args.server_log.as_deref(),
    )
    .await
    .with_context(|| format!("cannot start {} on {name}", binary.display()))?;
    eprintln!("server on {}, database {name}", started.origin);

    let outcome = drive(&binary, &started, &args).await;
    let (json_path, text_path) = match outcome {
        Ok(paths) => paths,
        Err(e) => {
            // A failed run still loses its server and database, or the next one inherits a full disk.
            if !args.keep {
                started.teardown().await;
            }
            return Err(e);
        }
    };
    if args.keep {
        eprintln!("left up: {name} at {}", started.url);
    } else {
        started.teardown().await;
    }
    println!("wrote {} and {}", json_path.display(), text_path.display());
    Ok(())
}

/// The measured part: drive, derive, price, write, and print the summary. The caller owns the teardown.
async fn drive(
    binary: &std::path::Path,
    server: &server::Server,
    args: &RunArgs,
) -> Result<(PathBuf, PathBuf)> {
    let opts = load::Options {
        scale: args.scale,
        variant: args.variant,
        seed: args.seed,
        backfill_days: args.backfill_days,
        backfill_requests_per_second: args.backfill_requests_per_second,
        steady_seconds: args.steady_seconds,
        peak_seconds: args.peak_seconds,
        ceiling_seconds: args.ceiling_seconds,
        drain_seconds: args.drain_seconds,
        readers: args.readers,
        reads_each: args.reads_each,
        watch_streams: args.watch_streams,
        lag_timeout_seconds: args.lag_timeout_seconds,
        compat_share: args.compat_share,
        max_devices_per_member: args.max_devices_per_member,
        dump_command: args.dump_command.clone(),
        server_log: server.log.clone(),
        deadline_seconds: args.deadline_seconds,
    };
    let driver = load::Driver::new(binary, server, opts)?;
    let report = driver.run(server).await?;
    let derived = report::derive(&report);
    let prices = cost::Prices::load(args.prices.as_deref())?;
    let invoices = cost::Invoices::load(args.invoices.as_deref())?;
    let cost = cost::monthly_cost(&prices, &derived.usage, &invoices, &derived.basis);
    let paths = report::write(&report, &derived, &cost, &args.out)?;
    print!("{}", report::summary(&report, &derived, &cost));
    let failed: u64 = report.phases.iter().map(|phase| phase.http_errors).sum();
    if failed > 0 && server.log.is_none() {
        eprintln!(
            "note: {failed} requests failed and this run kept no server log, so the report can only name the \
             status; rerun with --server-log to see what the server said about it"
        );
    }
    Ok(paths)
}
