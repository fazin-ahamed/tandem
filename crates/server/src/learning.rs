// SPDX-License-Identifier: AGPL-3.0-only
//! Opt-in, shared next-window experiment. No path to ledger or ranking decisions.
use crate::{AppState, auth::Caller, error::Result};
use axum::{Json, extract::State, http::StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, types::Json as DbJson};
use std::time::Duration;
use utoipa::ToSchema;
use uuid::Uuid;

const STEP: i64 = 600_000;
const MIN_MEMBERS: usize = 10;
type Input = [f64; 6];
type Sample = (Input, f64);
type Ensemble = [Option<Shard>; 4];

#[derive(Deserialize, Serialize)]
struct Shard {
    net: Net,
    fingerprint: Vec<u8>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct LearningChoice {
    participating: bool,
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct LearningStatus {
    participating: bool,
    generation: i64,
    evaluated_at: Option<DateTime<Utc>>,
    training_windows: Option<i32>,
    test_windows: Option<i32>,
    brier: Option<f64>,
    baseline: Option<f64>,
}

#[utoipa::path(get, path = "/api/v1/me/learning", tag = "research",
    responses((status = 200, body = LearningStatus)), security(("session" = [])))]
pub async fn status(State(state): State<AppState>, caller: Caller) -> Result<Json<LearningStatus>> {
    Ok(Json(
        sqlx::query_as(
            "SELECT EXISTS(SELECT FROM learning_members WHERE user_id=$1) participating,
        generation,evaluated_at,training_windows,test_windows,brier,baseline FROM shared_learner",
        )
        .bind(caller.member()?)
        .fetch_one(&state.db)
        .await?,
    ))
}

#[utoipa::path(put, path = "/api/v1/me/learning", tag = "research", request_body = LearningChoice,
    responses((status = 204)), security(("session" = [])))]
pub async fn participate(
    State(state): State<AppState>,
    caller: Caller,
    Json(choice): Json<LearningChoice>,
) -> Result<StatusCode> {
    let sql = if choice.participating {
        "INSERT INTO learning_members(user_id) VALUES($1) ON CONFLICT DO NOTHING"
    } else {
        "DELETE FROM learning_members WHERE user_id=$1"
    };
    sqlx::query(sql)
        .bind(caller.member()?)
        .execute(&state.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, Serialize, Clone)]
struct Net {
    hidden: [[f64; 7]; 8],
    output: [f64; 9],
}

fn linear<const N: usize>(w: &[f64], x: &[f64; N]) -> f64 {
    w[N] + w.iter().zip(x).map(|(a, b)| a * b).sum::<f64>()
}

impl Net {
    fn new() -> Self {
        serde_json::from_str(include_str!("learning_seed.json")).expect("tested synthetic seed")
    }

    fn predict(&self, x: &Input) -> ([f64; 8], f64) {
        let h = self.hidden.map(|w| linear(&w, x).tanh());
        (h, 1. / (1. + (-linear(&self.output, &h)).exp()))
    }

    fn fit(&mut self, rows: &[Sample]) {
        // Full-batch cross entropy. Each pass costs at most 128 * 144 windows.
        for _ in 0..24 {
            let mut grad = Self {
                hidden: [[0.; 7]; 8],
                output: [0.; 9],
            };
            for (x, y) in rows {
                let (h, p) = self.predict(x);
                let d = (p - y) * 0.3 / rows.len() as f64;
                grad.output[8] += d;
                for (i, a) in h.iter().enumerate() {
                    grad.output[i] += d * a;
                    let delta = d * self.output[i] * (1. - a * a);
                    grad.hidden[i][6] += delta;
                    for (j, v) in x.iter().enumerate() {
                        grad.hidden[i][j] += delta * v;
                    }
                }
            }
            for (w, g) in self
                .output
                .iter_mut()
                .chain(self.hidden.iter_mut().flatten())
                .zip(grad.output.iter().chain(grad.hidden.iter().flatten()))
            {
                *w = (*w - g).clamp(-5., 5.);
            }
        }
    }
}

#[derive(sqlx::FromRow)]
struct Window {
    member: Uuid,
    slot: i64,
    human: i64,
    agent: i64,
    prompts: i64,
    tools: i64,
    minutes: i64,
    last: i64,
}

impl Window {
    fn input(&self) -> Input {
        let count = |n: i64| (n as f64).ln_1p() / 8.;
        [
            count(self.human),
            count(self.agent),
            count(self.prompts),
            count(self.tools),
            self.minutes as f64 / 10.,
            self.last as f64 / STEP as f64,
        ]
    }
}

pub async fn train(db: &PgPool, now: i64) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    sqlx::query("SET LOCAL statement_timeout = '3s'")
        .execute(&mut *tx)
        .await?;
    let Some((revision, weights, previous)) =
        sqlx::query_as::<_, (i64, Option<DbJson<Ensemble>>, Option<Vec<u8>>)>(
            "SELECT revision,weights,fingerprint FROM shared_learner
         WHERE NOT EXISTS (SELECT FROM dirty_users WHERE due_at<=now())
         AND pg_try_advisory_xact_lock(893231074)",
        )
        .fetch_optional(&mut *tx)
        .await?
    else {
        return Ok(());
    };
    // Skip the partial interval and one full interval for late events. Bound work per member.
    let end = (now / STEP - 1) * STEP;
    let windows = sqlx::query_as::<_,Window>(
        "WITH members AS (SELECT user_id,joined_at FROM learning_members
            ORDER BY md5(user_id::text || ($1::bigint / 86400000)::text) LIMIT 128)
        SELECT m.user_id member, e.at_ms / 600000 AS slot,
            count(*) FILTER (WHERE actor='human') AS human,
            count(*) FILTER (WHERE actor='agent') AS agent,
            count(*) FILTER (WHERE event_type IN ('human.prompt.submit','human.intervention')) AS prompts,
            count(*) FILTER (WHERE event_type='agent.tool.start') AS tools,
            count(DISTINCT e.at_ms / 60000) FILTER (WHERE actor='human') AS minutes,
            coalesce(max(e.at_ms % 600000) FILTER (WHERE actor='human'),0) AS last
        FROM members m CROSS JOIN LATERAL (
            SELECT occurred_at_ms at_ms,event_type,envelope->>'actor' actor FROM tandem_uncontested_events
            WHERE user_id=m.user_id AND occurred_at_ms >= greatest($1::bigint - 604800000,
                ceil(extract(epoch FROM m.joined_at)/600)::bigint * 600000)
            AND occurred_at_ms < $1 AND received_at >= m.joined_at
            ORDER BY occurred_at_ms DESC,device_id,event_id,digest LIMIT 3000
        ) e WHERE actor IN ('human','agent') GROUP BY member,slot ORDER BY member,slot")
        .bind(end).fetch_all(&mut *tx).await?;
    let mut train = [const { Vec::new() }; 4];
    let mut test = Vec::new();
    let mut validation = [const { Vec::new() }; 4];
    let mut members = [0; 3];
    let mut included = Vec::new();
    let mut hashes = [(); 5].map(|_| Sha256::new());
    let mut rest = windows.as_slice();
    while let Some(first) = rest.first() {
        let n = rest.partition_point(|w| w.member == first.member);
        // Account-stable splits keep all of one person's windows together.
        let split = (first.member.as_bytes()[0] % 4).min(2);
        // Keep this assignment in sync with forget_learning_member().
        let shard = usize::from(first.member.as_bytes()[0] / 4 % 4);
        let rows = match split {
            0 => &mut test,
            1 => &mut validation[shard],
            _ => &mut train[shard],
        };
        let before = rows.len();
        for pair in rest[..n]
            .windows(2)
            .rev()
            .filter(|w| w[1].slot == w[0].slot + 1)
            .take(144)
        {
            let x = pair[0].input();
            let y = f64::from(pair[1].human > 0);
            let hash = &mut hashes[if split == 0 { 4 } else { shard }];
            hash.update(first.member.as_bytes());
            hash.update(pair[0].slot.to_le_bytes());
            for v in x.into_iter().chain([y]) {
                hash.update(v.to_le_bytes());
            }
            rows.push((x, y));
        }
        if rows.len() > before {
            members[split as usize] += 1;
            included.push(first.member);
        }
        rest = &rest[n..];
    }
    let fingerprints = hashes.map(|h| h.finalize().to_vec());
    let fingerprint = Sha256::digest(fingerprints.concat()).to_vec();
    let n = train.iter().map(Vec::len).sum::<usize>();
    if members.into_iter().any(|n| n < MIN_MEMBERS)
        || n < 100
        || validation.iter().map(Vec::len).sum::<usize>() < 50
        || test.len() < 50
        || previous.as_ref() == Some(&fingerprint)
    {
        return Ok(());
    }
    let mean = train.iter().flatten().map(|r| r.1).sum::<f64>() / n as f64;
    if mean == 0. || mean == 1. {
        return Ok(());
    }
    let n = n as i32;
    let t = test.len() as i32;
    let (net, brier, baseline) = tokio::task::spawn_blocking(move || {
        let mut ensemble = weights.map_or_else(Ensemble::default, |w| w.0);
        for (i, fingerprint) in fingerprints.into_iter().take(4).enumerate() {
            if train[i].is_empty()
                || validation[i].is_empty()
                || ensemble[i]
                    .as_ref()
                    .is_some_and(|s| s.fingerprint == fingerprint)
            {
                continue;
            }
            let previous = ensemble[i].take().map_or_else(Net::new, |s| s.net);
            let mut candidate = previous.clone();
            candidate.fit(&train[i]);
            let loss = |model: &Net| {
                validation[i]
                    .iter()
                    .map(|(x, y)| (model.predict(x).1 - y).powi(2))
                    .sum::<f64>()
                    / validation[i].len() as f64
            };
            let net = if loss(&candidate) + 0.0001 < loss(&previous) {
                candidate
            } else {
                previous
            };
            ensemble[i] = Some(Shard { net, fingerprint });
        }
        let seed = Net::new();
        let predict = |x: &Input| {
            ensemble
                .iter()
                .map(|s| s.as_ref().map_or(&seed, |s| &s.net).predict(x).1)
                .sum::<f64>()
                / 4.
        };
        let baseline =
            test.iter().map(|(_, y)| (mean - y).powi(2)).sum::<f64>() / test.len() as f64;
        let brier = test
            .iter()
            .map(|(x, y)| (predict(x) - y).powi(2))
            .sum::<f64>()
            / test.len() as f64;
        (ensemble, brier, baseline)
    })
    .await
    .map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
    sqlx::query("UPDATE learning_members SET included=true WHERE user_id=ANY($1) AND NOT included")
        .bind(included)
        .execute(&mut *tx)
        .await?;
    let saved = sqlx::query(
        "UPDATE shared_learner SET revision=revision+1,generation=generation+1,
        weights=$2,evaluated_at=now(),fingerprint=$3,training_windows=$4,test_windows=$5,
        brier=$6,baseline=$7 WHERE revision=$1",
    )
    .bind(revision)
    .bind(DbJson(net))
    .bind(fingerprint)
    .bind(n)
    .bind(t)
    .bind(brier)
    .bind(baseline)
    .execute(&mut *tx)
    .await?;
    if saved.rows_affected() == 0 {
        return tx.rollback().await;
    }
    tx.commit().await
}

pub async fn work(db: PgPool) {
    loop {
        if let Err(error) = train(&db, Utc::now().timestamp_millis()).await {
            tracing::warn!(%error,"shared learning deferred");
        }
        if let Err(error) = crate::time_learning::fit(&db).await {
            tracing::warn!(%error, "time calibration deferred");
        }
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
}

#[test]
fn synthetic_seed_matches_numpy() {
    let row = Window {
        member: Uuid::nil(),
        slot: 0,
        human: 1,
        agent: 2,
        prompts: 0,
        tools: 1,
        minutes: 1,
        last: 300_000,
    };
    assert!((Net::new().predict(&row.input()).1 - 0.8074037012527774).abs() < 1e-10);
}
