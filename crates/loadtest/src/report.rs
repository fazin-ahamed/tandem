// SPDX-License-Identifier: AGPL-3.0-only
//! What a run leaves behind: the per-hour figures a capacity question is actually asked in, the usage a cost
//! model consumes, and the two files a reader opens. Anything scaled up from a smaller run says so here rather
//! than arriving as a plain number.

use crate::cost::{self, Cost, Usage};
use crate::load::{Phase, Reads, Report};
use crate::model::{self, REFERENCE_TRACKED_HOURS};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The vCPU a month would hold, from core-seconds per tracked hour and the model's hours.
fn cpu_seconds_per_volume(cpu_seconds: Option<f64>, hours: f64) -> Option<f64> {
    cpu_seconds.map(|s| s / hours * REFERENCE_TRACKED_HOURS as f64 / MONTH_SECONDS)
}

/// A GiB in bytes, the unit every storage figure below is quoted in.
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
/// Seconds in the reference month, which is what turns a per-second rate into a held-for-a-month quantity.
const MONTH_SECONDS: f64 = model::MONTH_SECONDS as f64;

/// A run reduced to per-tracked-hour figures, plus the same numbers multiplied up to the model's month.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Derived {
    /// Tracked hours the run put in the database, from the events the server accepted.
    pub tracked_hours: f64,
    pub events_accepted: u64,
    pub events_per_hour: u64,
    /// Reference month hours over measured hours. Every `reference_*` field is a per-hour figure times this.
    pub to_reference: f64,
    pub database_bytes: u64,
    pub index_bytes: u64,
    pub database_bytes_per_hour: f64,
    pub database_bytes_per_event: f64,
    pub reference_database_gib: f64,
    /// Rows per tracked hour, by table, biggest first.
    pub rows_per_hour: Vec<(String, f64)>,
    pub rows_per_event: Vec<(String, f64)>,
    pub backup_bytes: Option<u64>,
    pub cpu_seconds: Option<f64>,
    pub cpu_seconds_per_hour: Option<f64>,
    /// vCPU a month of the reference load would hold, from the measured core-seconds per tracked hour.
    pub reference_vcpu: Option<f64>,
    pub peak_rss_mib: Option<f64>,
    pub peak_cpu_percent: Option<f64>,
    /// Bytes this run sent out per tracked hour: ingest responses plus the reads it made.
    pub egress_bytes_per_hour: f64,
    pub reference_egress_gib: f64,
    /// Database operations the run caused per tracked hour, and the month's worth.
    pub transactions_per_hour: f64,
    pub blocks_read_per_hour: f64,
    pub reference_io_millions: f64,
    /// The run's own consumption, before any scaling, so a reader can check the multipliers by hand.
    pub measured_usage: Usage,
    /// What each measured component was multiplied by to reach `usage`.
    pub usage_factors: Usage,
    /// The usage a cost model prices, and whether it was measured or scaled.
    pub usage: Usage,
    pub basis: String,
    /// Which figures in here are extrapolated rather than observed.
    pub extrapolated: Vec<String>,
}

/// Hours of work the database holds: the events a run got accepted, read back through the model's own rate.
pub fn tracked_hours(report: &Report) -> f64 {
    let per_hour = model::events_per_hour(report.options.variant) as f64;
    let accepted: u64 = report.phases.iter().map(|p| p.accepted).sum();
    if per_hour <= 0.0 {
        return 0.0;
    }
    accepted as f64 / per_hour
}

/// Bytes out per tracked hour, counting every response body the driver read.
fn egress_bytes(report: &Report) -> u64 {
    let ingest: u64 = report.phases.iter().map(|p| p.bytes_received).sum();
    let reads: u64 = report
        .reads_during_load
        .values()
        .chain(report.reads_quiet.values())
        .map(|r| r.bytes_received)
        .sum();
    ingest + reads
}

pub fn derive(report: &Report) -> Derived {
    let hours = tracked_hours(report).max(f64::EPSILON);
    let accepted: u64 = report.phases.iter().map(|p| p.accepted).sum();
    let to_reference = REFERENCE_TRACKED_HOURS as f64 / hours;
    let per_hour = |bytes: u64| bytes as f64 / hours;
    let rows_per_hour: Vec<(String, f64)> = report
        .db
        .tables
        .iter()
        .map(|(name, rows)| (name.clone(), *rows as f64 / hours))
        .collect();
    let rows_per_event: Vec<(String, f64)> = if accepted > 0 {
        report
            .db
            .tables
            .iter()
            .map(|(name, rows)| (name.clone(), *rows as f64 / accepted as f64))
            .collect()
    } else {
        Vec::new()
    };
    let cpu_seconds_per_hour = report.resources.cpu_seconds.map(|s| s / hours);
    let reference_vcpu = cpu_seconds_per_volume(report.resources.cpu_seconds, hours);
    let transactions_per_hour = report.counters.transactions as f64 / hours;
    let blocks_read_per_hour = report.counters.blocks_read as f64 / hours;
    let egress_bytes_per_hour = per_hour(egress_bytes(report));
    // The run's own month-to-date consumption, as it happened.
    let measured_usage = Usage {
        // Cores, as a share of one core held over the wall clock: a rate, not a volume.
        vcpu: report
            .resources
            .cpu_seconds
            .map(|s| s / report.resources.wall_seconds.max(1.0))
            .unwrap_or(0.0),
        memory_gib: report.resources.peak_rss_mib.unwrap_or(0.0) / 1024.0,
        database_storage_gib: report.db.total_bytes as f64 / GIB,
        database_io_millions: report.counters.blocks_read as f64 / 1e6,
        backup_storage_gib: report.backup.bytes.unwrap_or(0) as f64 / GIB,
        egress_gib: egress_bytes(report) as f64 / GIB,
        monitoring_units: 0.0,
    };
    // The extrapolation, kept as the multipliers it is: volumes grow with the model's tracked hours, and the two
    // held quantities do not.
    let usage_factors = Usage {
        // Core-seconds per tracked hour, over a month of the model's hours: the same load rate held longer.
        vcpu: to_reference * report.resources.wall_seconds / MONTH_SECONDS,
        memory_gib: 1.0,
        database_storage_gib: to_reference,
        database_io_millions: to_reference,
        // One dump a day of a database that has grown to the model's month.
        backup_storage_gib: to_reference * 30.0,
        egress_gib: to_reference,
        monitoring_units: 0.0,
    };
    let usage = cost::scale_usage(&measured_usage, &usage_factors);
    let basis = if to_reference > 1.05 {
        "extrapolated"
    } else {
        "measured"
    }
    .to_owned();
    let mut extrapolated = vec![
        "every *_per_hour figure is a run total over the hours the run actually loaded".to_owned(),
        format!(
            "every reference_* figure is a per-hour figure times {to_reference:.0}, the ratio of the model's {} \
             tracked hours to this run's {hours:.0}: linear, with no queueing and no ceiling in it"
                ,
            REFERENCE_TRACKED_HOURS
        ),
        "the month's vCPU is core-seconds per tracked hour times the model's hours: it assumes the same mean load \
         for 30 days, which a month of real members does not have"
            .to_owned(),
        "GiB RAM held is one process's peak resident set held for a month, with no population factor: the run \
         measured the server's own RSS, not memory per member, so a reference month's member count is outside what \
         was measured here"
            .to_owned(),
        "backups are one dump of this run's database, grown to the model's month and kept 30 times"
            .to_owned(),
        "monitoring volume was not measured at all, so its usage is zero: a zero cost line there means nothing \
         was counted, not that a provider was quoted for it"
            .to_owned(),
    ];
    if report.devices_per_member < model::PEAK_FACTORS[1] as u64 {
        extrapolated.push(format!(
            "the 30x phase held {} device streams where the model asks for members times 30, so its peak rate is \
             a rate reached, not a population reached",
            report.devices
        ));
    }
    Derived {
        tracked_hours: hours,
        events_accepted: accepted,
        events_per_hour: model::events_per_hour(report.options.variant),
        to_reference,
        database_bytes: report.db.total_bytes,
        index_bytes: report.db.index_bytes,
        database_bytes_per_hour: per_hour(report.db.total_bytes),
        database_bytes_per_event: if accepted > 0 {
            report.db.total_bytes as f64 / accepted as f64
        } else {
            0.0
        },
        reference_database_gib: usage.database_storage_gib,
        rows_per_hour,
        rows_per_event,
        backup_bytes: report.backup.bytes,
        cpu_seconds: report.resources.cpu_seconds,
        cpu_seconds_per_hour,
        reference_vcpu,
        peak_rss_mib: report.resources.peak_rss_mib,
        peak_cpu_percent: report.resources.peak_cpu_percent,
        egress_bytes_per_hour,
        reference_egress_gib: usage.egress_gib,
        transactions_per_hour,
        blocks_read_per_hour,
        reference_io_millions: usage.database_io_millions,
        measured_usage,
        usage_factors,
        usage,
        basis,
        extrapolated,
    }
}

/// The whole run as one JSON value: what was asked for, what was sent, what it cost, and what was not measured.
pub fn document(report: &Report, derived: &Derived, cost: &Cost) -> Result<Value> {
    let report = serde_json::to_value(report).context("the report did not serialise")?;
    Ok(json!({
        "schema": 1,
        "scale": report["options"]["scale"],
        "variant": report["options"]["variant"],
        "report": report,
        "derived": serde_json::to_value(derived).context("the derived figures did not serialise")?,
        "cost": serde_json::to_value(cost).context("the cost did not serialise")?,
    }))
}

/// Writes the run's JSON and its human summary next to each other, and says where they went.
pub fn write(
    report: &Report,
    derived: &Derived,
    cost: &Cost,
    dir: &Path,
) -> Result<(PathBuf, PathBuf)> {
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let stem = format!(
        "run-{}x-{}-{}",
        report.options.variant,
        report.started_at.replace([':', '-'], ""),
        report.database
    );
    let json_path = dir.join(format!("{stem}.json"));
    let text_path = dir.join(format!("{stem}.txt"));
    let text = serde_json::to_string_pretty(&document(report, derived, cost)?)?;
    std::fs::write(&json_path, text)
        .with_context(|| format!("cannot write {}", json_path.display()))?;
    std::fs::write(&text_path, summary(report, derived, cost))
        .with_context(|| format!("cannot write {}", text_path.display()))?;
    Ok((json_path, text_path))
}

/// Reload a run's usage from its JSON, so `cost` prices measured numbers instead of a guess.
pub fn read_usage(path: &Path) -> Result<Usage> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    let value: Value =
        serde_json::from_str(&text).with_context(|| format!("{} is not JSON", path.display()))?;
    let usage = value
        .get("derived")
        .and_then(|d| d.get("usage"))
        .cloned()
        .context("the file has no derived.usage: it is not a loadtest run")?;
    Ok(serde_json::from_value(usage).context("derived.usage does not read as a usage")?)
}

fn ms(when: Option<f64>) -> String {
    when.map(|v| format!("{v:.0} ms"))
        .unwrap_or_else(|| "not measured".to_owned())
}

/// A number that may not exist. A gap is printed as a gap: `0` would read as a measurement of nothing.
fn number(when: Option<f64>, format: &str) -> String {
    match (when, format) {
        (Some(v), "%.0") => format!("{v:.0}"),
        (Some(v), "%.1") => format!("{v:.1}"),
        (Some(v), _) => format!("{v:.2}"),
        (None, _) => "not measured".to_owned(),
    }
}

fn gib(bytes: f64) -> String {
    format!("{:.2} GiB", bytes / GIB)
}

/// Bytes at the unit that fits, so a small run's backup reads "414 KiB" rather than "0.00 GiB".
fn human_bytes(bytes: f64) -> String {
    let units = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < units.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{value:.0} {}", units[unit])
    } else {
        format!("{value:.1} {}", units[unit])
    }
}

/// The share of a target rate a phase held. Past double the target a percentage stops carrying information: the
/// ceiling phase aims at a rate one device cannot reach because the limiter refuses it, so it says "681x".
fn percent(ratio: f64) -> String {
    if ratio > 2.0 {
        format!("{ratio:.0}x")
    } else {
        format!("{:.1}%", ratio * 100.0)
    }
}

fn line(phase: &Phase) -> String {
    let mut out = format!(
        "  {:<26} {:>6.0} s  streams {:>4}  reqs {:>7}  events {:>8}  {}/s vs {}/s target  attainment {}  \
         p50 {}  p95 {}  p99 {}  errors {}",
        phase.name,
        phase.seconds,
        phase.streams,
        phase.requests,
        phase.events_sent,
        format!("{:.1}", phase.achieved_uploads_per_second),
        format!("{:.1}", phase.target_uploads_per_second),
        percent(phase.rate_attainment),
        ms(phase.ingest.p50_ms),
        ms(phase.ingest.p95_ms),
        ms(phase.ingest.p99_ms),
        percent(phase.error_rate),
    );
    if phase.throttled > 0 {
        // Every value counted, because a run that refused thousands of requests has no readable raw list.
        let values = phase
            .retry_after_values
            .iter()
            .map(|(seconds, count)| format!("{seconds} s x {count}"))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!(
            "  throttled {} (Retry-After {values})",
            phase.throttled
        ));
    }
    if !phase.http_error_status.is_empty() {
        // The codes carry the finding: a 413 is this driver's own batch, a 500 is the server's,
        // and "no response" is a connection that died.
        let codes = phase
            .http_error_status
            .iter()
            .map(|(status, count)| {
                if *status == 0 {
                    format!("no response x {count}")
                } else {
                    format!("{status} x {count}")
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!("  failed [{codes}]"));
    }
    if phase.duplicates > 0 || phase.conflicts > 0 || phase.rejected > 0 {
        out.push_str(&format!(
            "  duplicate {} conflict {} rejected {}",
            phase.duplicates, phase.conflicts, phase.rejected
        ));
    }
    out.push('\n');
    if let Some(note) = &phase.note {
        out.push_str(&format!("      note: {note}\n"));
    }
    out
}

fn read_line(label: &str, reads: &Reads) -> String {
    format!(
        "  {:<44} {:>5} reads  p50 {}  p95 {}  p99 {}  max {}  mean body {}  errors {}  {} the {:.0} ms target{}",
        label,
        reads.requests,
        ms(reads.latency.p50_ms),
        ms(reads.latency.p95_ms),
        ms(reads.latency.p99_ms),
        ms(reads.latency.max_ms),
        if reads.checked > 0 {
            human_bytes(reads.bytes_received as f64 / reads.checked as f64)
        } else {
            "none".to_owned()
        },
        reads.errors,
        match reads.meets_target {
            Some(true) => "meets",
            Some(false) => "misses",
            None => "did not reach",
        },
        reads.target_ms,
        if reads.errors > 0 {
            // A failed read is only useful if the report says how it failed. 0 means no response arrived.
            let codes = reads
                .statuses
                .iter()
                .map(|(code, n)| format!("{code}x{n}"))
                .collect::<Vec<_>>()
                .join(" ");
            format!(", answered with {codes}")
        } else if reads.checked < reads.requests {
            format!(
                ", {} of {} bodies carried the fields the route promises",
                reads.checked, reads.requests
            )
        } else {
            String::new()
        }
    )
}

/// The run in words, with the scale stated first so no number below it can be read as the reference month.
pub fn summary(report: &Report, derived: &Derived, cost: &Cost) -> String {
    let opts = &report.options;
    let mut out = String::new();
    out.push_str(&format!(
        "Tandem load test, {}x agent-heavy variant, scale {:.4}\n\
         started {}  seed {}  members {}  devices {} ({} per member)  provisioned in {:.1} s  run {:.0} s\n\
         server {}  database {}\n",
        opts.variant,
        opts.scale,
        report.started_at,
        opts.seed,
        report.members,
        report.devices,
        report.devices_per_member,
        report.provision_seconds,
        report.seconds,
        report.server_version,
        report.database,
    ));
    out.push_str(&format!(
        "\nHOST\n  {}\n",
        report
            .host
            .iter()
            .map(|(k, v)| format!("{k}: {v}"))
            .collect::<Vec<_>>()
            .join("\n  ")
    ));
    out.push_str(&format!(
        "\nMODEL\n  reference month: {} members, {} tracked hours, {} events at {}x, {} uploads\n  \
         section 18.1's own arithmetic: {} records from {} events an hour, and this model sends {} an hour, so its \
         1x is {:.2} the spec's count: every figure here is the heavier case\n  \
         this run: {} members, {:.0} tracked hours, {} events accepted\n  \
         reference average: {:.2} uploads/s, {:.2} events/s, {:.2} heartbeats/s\n  \
         hours measured per reference hour: 1 in {:.0}\n",
        report.plan.reference.members,
        report.plan.reference.tracked_hours,
        report.plan.reference.events,
        opts.variant,
        report.plan.reference.uploads,
        model::SPEC_RECORDS,
        model::SPEC_EVENTS_PER_HOUR,
        model::events_per_hour(opts.variant),
        report.plan.reference.events as f64 / model::SPEC_RECORDS as f64,
        report.members,
        derived.tracked_hours,
        derived.events_accepted,
        report.plan.reference.average.uploads_per_second,
        report.plan.reference.average.events_per_second,
        report.plan.reference.average.heartbeats_per_second,
        derived.to_reference,
    ));
    out.push_str("\nPHASES\n");
    for phase in &report.phases {
        out.push_str(&line(phase));
    }
    out.push_str(&format!(
        "\nRECONCILIATION\n  ingest to a fresh ledger: p50 {}  p95 {}  p99 {}  max {}  of {} watched uploads, {} \
         probes timed out; {} were judged fresh because the dirty queue emptied and no new revision appeared, which \
         is what the server does when the recomputed ledger did not differ\n  \
         the server debounces a dirty member for {:.0} s, so nothing below that is a measurement of the queue\n  \
         dirty_users: peak {}, after the backfill {}, at the end {}; the queue {} in {:.0} s\n",
        ms(report.lag.ingest_to_ledger.p50_ms),
        ms(report.lag.ingest_to_ledger.p95_ms),
        ms(report.lag.ingest_to_ledger.p99_ms),
        ms(report.lag.ingest_to_ledger.max_ms),
        report.lag.probes,
        report.lag.timed_out,
        report.lag.queued_clear,
        report.lag.debounce_seconds,
        report.lag.queue_depth_peak,
        report.lag.queue_depth_after_backfill,
        report.lag.queue_depth_last,
        if report.lag.drain_complete {
            "emptied"
        } else {
            "had not emptied"
        },
        report.lag.drain_seconds,
    ));
    out.push_str(&format!(
        "\nSTREAMS\n  SSE: {} opened, {} invalidations, delay p50 {} p95 {} max {} ({})\n",
        report.sse.opened,
        report.sse.events,
        ms(report.sse.delay.p50_ms),
        ms(report.sse.delay.p95_ms),
        ms(report.sse.delay.max_ms),
        report.sse.note
    ));
    out.push_str(&format!(
        "\nWEBHOOKS\n  receiver {}: {} created, {} rows, {} attempted, {} delivered, {} dead, gaps {:?} s\n  {}\n",
        report.webhooks.url,
        if report.webhooks.created { "route accepted" } else { "route refused" },
        report.webhooks.deliveries,
        report.webhooks.attempted,
        report.webhooks.delivered,
        report.webhooks.dead,
        report.webhooks.backoff_seconds,
        report.webhooks.note
    ));
    out.push_str("\nREADS\n");
    for (label, reads) in &report.reads_during_load {
        out.push_str(&read_line(&format!("{label} (during load)"), reads));
        out.push('\n');
    }
    for (label, reads) in &report.reads_quiet {
        out.push_str(&read_line(&format!("{label} (quiet)"), reads));
        out.push('\n');
    }
    out.push_str(&format!(
        "\nINGEST INTEGRITY\n  compat: {} requests, {} heartbeats, p50 {} p95 {} max {}, {} errors, {} skipped as \
         ai coding, {} new project rows (the beats name the member's own project, so zero new rows is the expected \
         answer)\n  \
         idempotency: {} resends -> {} duplicates, {} changed resends -> {} conflicts, {} out-of-window \
         rejected\n  refusals: {:?}\n  privacy: {} of {} probe events stored carry the probe path and {} carry the prompt free text (both must be \
         zero); the compat route derived {:?}\n",
        report.compat.requests,
        report.compat.heartbeats,
        ms(report.compat.latency.p50_ms),
        ms(report.compat.latency.p95_ms),
        ms(report.compat.latency.max_ms),
        report.compat.errors,
        report.compat.skipped,
        report.compat.projects,
        report.idempotency.resent,
        report.idempotency.seen_duplicate,
        report.idempotency.resent_changed,
        report.idempotency.seen_conflict,
        report.idempotency.seen_rejected,
        report.idempotency.refusals,
        report.privacy.path_in_events,
        report.privacy.events_checked,
        report.privacy.branch_in_events,
        report.privacy.derived_project,
    ));
    out.push_str(&format!("  {}\n", report.privacy.note));
    out.push_str(&format!(
        "\nSERVER\n  CPU {}% mean, {}% peak of one core, {} core-seconds over {:.0} s wall\n  \
         RSS peak {} MiB  sampler {}  backends at the end {}\n",
        number(report.resources.mean_cpu_percent, "%.0"),
        number(report.resources.peak_cpu_percent, "%.0"),
        number(report.resources.cpu_seconds, "%.1"),
        report.resources.wall_seconds,
        number(report.resources.peak_rss_mib, "%.0"),
        report.resources.platform,
        report.counters.backends,
    ));
    out.push_str(&format!(
        "\nDATABASE\n  {} total ({} of it indexes), {} rows in the run\n  \
         growth: {:.0} bytes per tracked hour, {:.0} bytes per event\n  \
         the model's month at that rate: {} of database (extrapolated, linear in tracked hours)\n  \
         counters for this run: {} transactions, {} rows read, {} blocks read from disk, {} found in cache, \
         {} temp files, {} deadlocks\n  cache hit ratio {}\n",
        human_bytes(report.db.total_bytes as f64),
        human_bytes(report.db.index_bytes as f64),
        report.db.tables.iter().map(|(_, r)| r).sum::<u64>(),
        derived.database_bytes_per_hour,
        derived.database_bytes_per_event,
        gib(derived.reference_database_gib * GIB),
        report.counters.transactions,
        report.counters.queries_returned_rows,
        report.counters.blocks_read,
        report.counters.blocks_hit,
        report.counters.temp_files,
        report.counters.deadlocks,
        report
            .cache_hit_ratio
            .map(percent)
            .unwrap_or_else(|| "not measured".to_owned()),
    ));
    out.push_str("  rows per tracked hour: ");
    out.push_str(
        &derived
            .rows_per_hour
            .iter()
            .take(8)
            .map(|(n, r)| format!("{n} {r:.0}"))
            .collect::<Vec<_>>()
            .join(", "),
    );
    out.push('\n');
    out.push_str(&format!(
        "  backup: {}\n",
        match report.backup.bytes {
            Some(b) => format!(
                "{}, {} bytes, {}",
                human_bytes(b as f64),
                b,
                report.backup.why
            ),
            None => format!("not measured: {}", report.backup.why),
        }
    ));
    out.push_str(&format!(
        "\nPLANS\n{}",
        report
            .explains
            .iter()
            .map(|e| match &e.error {
                Some(err) => format!("  {}: not planned, {err}\n", e.name),
                None => format!(
                    "  {}: {} rows in {} ({})\n",
                    e.name,
                    e.rows.unwrap_or(-1),
                    ms(e.milliseconds),
                    e.plan.lines().next().unwrap_or("").trim()
                ),
            })
            .collect::<Vec<_>>()
            .join("")
    ));
    out.push_str(&format!(
        "\nEXTRAPOLATED MONTH\n  {:.4} vCPU held ({:.0} core-seconds of work), {:.4} GiB RAM held for the month, \
         {} database, {:.1} million read operations, {:.1} GiB egress\n  basis: {}\n",
        derived.usage.vcpu,
        derived.usage.vcpu * MONTH_SECONDS,
        derived.usage.memory_gib,
        gib(derived.usage.database_storage_gib * GIB),
        derived.usage.database_io_millions,
        derived.usage.egress_gib,
        derived.basis
    ));
    for note in &derived.extrapolated {
        out.push_str(&format!("  - {note}\n"));
    }
    out.push_str(&format!(
        "\nCOST\n  {}\n  against Addendum 11's planning envelope of {:.0} USD a month, under the {:.0} USD ceiling\n  \
         what this prices is the work a month does, not the machine it sits on: the compute line is the CPU the \
         measured workload burned, so a month with no traffic at all still prices near zero even though a hosted \
         deployment holds a plan whether events arrive or not. The plan price is an input this tool does not have\n",
        cost.claim(),
        cost::PLANNED_ALLOC_USD,
        cost::BOUNTY_CAP_USD
    ));
    out.push_str(&format!(
        "  components: {} (a component with no cited price is reported unpriced, and a partial total is never \
         printed as a bill)\n",
        [
            ("compute", &cost.compute),
            ("database", &cost.database),
            ("objects", &cost.objects),
            ("egress", &cost.egress),
            ("monitoring", &cost.monitoring),
        ]
        .iter()
        .map(|(name, line)| match line {
            Some(l) => format!("{name} {:.2}", l.usd),
            None => format!("{name} unpriced"),
        })
        .collect::<Vec<_>>()
        .join(", ")
    ));
    if !cost.missing.is_empty() {
        out.push_str(&format!(
            "  prices not supplied: {}\n",
            cost.missing.join(", ")
        ));
    }
    out.push_str(&format!(
        "  the cap claim: {} ({}), which needs invoices as well as this measurement\n",
        if cost.verified() {
            "possible"
        } else {
            "refused"
        },
        cost.unverified
            .clone()
            .unwrap_or_else(|| "invoices on file".to_owned())
    ));
    out.push_str("\nNOT MEASURED HERE\n");
    for note in &report.not_measured {
        out.push_str(&format!("  - {note}\n"));
    }
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::Report;
    use crate::model::plan;

    /// A report with one phase that took a known number of events, so the per-hour arithmetic can be checked
    /// against a hand division.
    fn fixture(variant: u64, events: u64, hours_expected: f64) -> Report {
        let mut opts = crate::load::Options::default();
        opts.variant = variant;
        let mut report = Report {
            started_at: "2026-12-06T00:00:00Z".to_owned(),
            options: opts.clone(),
            plan: plan(opts.scale, opts.variant),
            host: Default::default(),
            server_version: "test".to_owned(),
            database: "lt_test".to_owned(),
            members: 4,
            devices: 8,
            devices_per_member: 2,
            provision_seconds: 1.0,
            seconds: 100.0,
            phases: Vec::new(),
            reads_during_load: Default::default(),
            reads_quiet: Default::default(),
            lag: crate::load::Lag {
                ingest_to_ledger: Default::default(),
                probes: 0,
                queued_clear: 0,
                timed_out: 0,
                debounce_seconds: 3.0,
                queue_depth_peak: 0,
                queue_depth_after_backfill: 0,
                queue_depth_last: 0,
                drain_seconds: 0.0,
                drain_complete: true,
            },
            sse: crate::load::Sse {
                opened: 0,
                events: 0,
                delay: Default::default(),
                note: "test".to_owned(),
            },
            webhooks: crate::load::WebhookProbe {
                url: String::new(),
                created: false,
                deliveries: 0,
                attempted: 0,
                dead: 0,
                delivered: 0,
                first_error: None,
                backoff_seconds: Vec::new(),
                note: "test".to_owned(),
            },
            privacy: Default::default(),
            idempotency: crate::load::Idempotency {
                resent: 0,
                seen_duplicate: 0,
                resent_changed: 0,
                seen_conflict: 0,
                seen_rejected: 0,
                refusals: Vec::new(),
                notes: Vec::new(),
            },
            compat: Default::default(),
            counters: Default::default(),
            cache_hit_ratio: None,
            resources: Default::default(),
            db: crate::server::DbStats {
                total_bytes: 8 * 1024 * 1024,
                index_bytes: 1024 * 1024,
                tables: vec![("events".to_owned(), events)],
                relations: Vec::new(),
            },
            explains: Vec::new(),
            backup: crate::measure::Backup {
                bytes: None,
                why: "test".to_owned(),
                command: None,
            },
            not_measured: Vec::new(),
        };
        report.phases.push(Phase {
            name: "fixture".to_owned(),
            seconds: 100.0,
            streams: 4,
            requests: 10,
            events_sent: events,
            accepted: events,
            duplicates: 0,
            conflicts: 0,
            rejected: 0,
            http_errors: 0,
            http_error_status: Default::default(),
            throttled: 0,
            timeouts: 0,
            error_rate: 0.0,
            bytes_sent: 0,
            bytes_received: 0,
            mean_events_per_request: events as f64 / 10.0,
            target_uploads_per_second: 0.0,
            target_events_per_second: 0.0,
            achieved_uploads_per_second: 0.1,
            achieved_events_per_second: 0.0,
            rate_attainment: 1.0,
            retry_after_seconds: Vec::new(),
            retry_after_values: Default::default(),
            ingest: Default::default(),
            note: None,
        });
        let hours = tracked_hours(&report);
        assert!(
            (hours - hours_expected).abs() < 1e-6,
            "the fixture's hours are {hours}, expected {hours_expected}"
        );
        report
    }

    #[test]
    fn hours_come_from_accepted_events_at_the_models_rate() {
        let per_hour = model::events_per_hour(1) as f64;
        let report = fixture(1, per_hour as u64, 1.0);
        let derived = derive(&report);
        assert_eq!(derived.events_accepted, per_hour as u64);
        // One tracked hour, eight MiB of database: the per-hour figure is the run's own size.
        assert!(
            (derived.database_bytes_per_hour - 8.0 * 1024.0 * 1024.0).abs() < 1.0,
            "got {}",
            derived.database_bytes_per_hour
        );
        assert_eq!(derived.rows_per_hour[0].0, "events");
        assert_eq!(derived.rows_per_hour[0].1, per_hour);
        // The month is the model's hours, so the ratio says how far the run was from it.
        assert!(derived.to_reference > REFERENCE_TRACKED_HOURS as f64 * 0.9);
        assert_eq!(derived.basis, "extrapolated");
    }

    #[test]
    fn the_usage_a_cost_model_reads_is_the_extrapolated_month() {
        let report = fixture(1, model::events_per_hour(1), 1.0);
        let derived = derive(&report);
        assert!(
            derived.usage.database_storage_gib > 0.0,
            "storage must be a month's, not a run's"
        );
        // Nothing was measured for monitoring, so the usage says zero instead of a plausible unit count.
        assert_eq!(derived.usage.monitoring_units, 0.0);
        assert!(
            derived
                .extrapolated
                .iter()
                .any(|n| n.contains("monitoring volume was not measured")),
            "an unmeasured component has to be named"
        );
    }

    #[test]
    fn a_summary_states_the_scale_before_any_number() {
        let report = fixture(2, model::events_per_hour(2), 1.0);
        let derived = derive(&report);
        let invoices = crate::cost::Invoices::default();
        let prices = crate::cost::Prices::default();
        let cost = crate::cost::monthly_cost(&prices, &derived.usage, &invoices, &derived.basis);
        let text = summary(&report, &derived, &cost);
        let head = text.lines().next().unwrap_or("");
        assert!(
            head.contains("scale"),
            "the first line states the scale: {head}"
        );
        assert!(
            text.contains("NOT MEASURED"),
            "the summary lists what it did not measure"
        );
        assert!(
            text.contains("unpriced") || text.contains("not priced"),
            "an empty price list reads as unpriced"
        );
        assert!(
            text.contains("no invoice"),
            "the cap claim names the missing evidence"
        );
        // M61's honesty rule: a model's total is never printed as met.
        assert!(
            !text.contains("cap met"),
            "a model cannot claim the cap: {}",
            cost.claim()
        );
    }
}
