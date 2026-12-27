// SPDX-License-Identifier: AGPL-3.0-only
//! Request limits, in memory per process: each instance counts on its own. A proxy in front may limit too.

use crate::AppState;
use crate::error::Problem;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;
use std::time::Instant;

/// Tokens refill at `per_second` up to `burst`.
#[derive(Clone, Copy, Debug)]
pub struct Rate {
    pub per_second: f64,
    pub burst: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Every request to this process.
    pub total: Rate,
    /// Sign-in, device registration and the codes for it, where a short code is exchanged for a key, per client address.
    pub sensitive: Rate,
    /// Everything one device key or app token sends.
    pub credential: Rate,
    /// Other requests from one client address.
    pub client: Rate,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            total: Rate {
                per_second: 1000.0,
                burst: 200.0,
            },
            sensitive: Rate {
                per_second: 1.0 / 3.0,
                burst: 20.0,
            },
            credential: Rate {
                per_second: 2.0,
                burst: 120.0,
            },
            client: Rate {
                per_second: 20.0,
                burst: 100.0,
            },
        }
    }
}

/// How the client's address is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientAddress {
    /// The TCP peer: the server is reached directly.
    Peer,
    /// The last X-Forwarded-For entry, which a trusted proxy such as Cloud Run or Caddy appends.
    Forwarded,
}

const MAX_KEYS: usize = 100_000;

pub struct Limiter {
    pub limits: Limits,
    pub address: ClientAddress,
    buckets: Mutex<HashMap<[u8; 17], (f64, Instant)>>,
}

impl Limiter {
    pub fn new(limits: Limits, address: ClientAddress) -> Self {
        Limiter {
            limits,
            address,
            buckets: Mutex::new(HashMap::new()),
        }
    }

    /// Takes one token, or returns how many seconds until one is free.
    pub fn take(&self, class: u8, key: &[u8], rate: Rate, now: Instant) -> Result<(), u64> {
        let mut id = [0u8; 17];
        id[0] = class;
        id[1..].copy_from_slice(&Sha256::digest(key)[..16]);
        let mut buckets = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        if buckets.len() >= MAX_KEYS && !buckets.contains_key(&id) {
            // Drop buckets idle long enough to have refilled; they'd start full again anyway.
            buckets.retain(|_, (_, last)| now.duration_since(*last).as_secs_f64() < 120.0);
            if buckets.len() >= MAX_KEYS {
                return Err(1);
            }
        }
        let (tokens, last) = buckets.entry(id).or_insert((rate.burst, now));
        *tokens =
            (*tokens + now.duration_since(*last).as_secs_f64() * rate.per_second).min(rate.burst);
        *last = now;
        if *tokens >= 1.0 {
            *tokens -= 1.0;
            Ok(())
        } else {
            Err(((1.0 - *tokens) / rate.per_second).ceil() as u64)
        }
    }

    // Admission reserves a slot even for a plausible-looking but bogus
    // credential. Return it on a durable ACK or when the credential
    // bucket itself rejected the request before reaching any handler.
    // The process and per-credential budgets are never refunded.
    fn release_upload(&self, client: &str) {
        let mut id = [0u8; 17];
        id[0] = 4;
        id[1..].copy_from_slice(&Sha256::digest(client.as_bytes())[..16]);
        let mut buckets = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((remaining, _)) = buckets.get_mut(&id) {
            *remaining = (*remaining + 1.).min(self.limits.client.burst);
        }
    }

    fn client(&self, request: &Request) -> String {
        if self.address == ClientAddress::Forwarded {
            let forwarded = request
                .headers()
                .get_all("x-forwarded-for")
                .iter()
                .filter_map(|v| v.to_str().ok())
                .flat_map(|v| v.split(','))
                .last()
                .and_then(|v| v.trim().parse::<IpAddr>().ok());
            if let Some(ip) = forwarded {
                return ip.to_string();
            }
        }
        request
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .map_or_else(|| "unknown".to_owned(), |c| c.0.ip().to_string())
    }
}

fn sensitive(path: &str) -> bool {
    matches!(
        path,
        "/api/v1/auth/login"
            | "/api/v1/devices/register"
            | "/api/v1/devices/browser-codes"
            | "/api/v1/auth/hackclub/start"
            | "/api/v1/auth/hackclub/callback"
    )
}

fn too_many(wait: u64) -> Response {
    let mut response = Problem::new(
        StatusCode::TOO_MANY_REQUESTS,
        "rate_limited",
        "Too many requests. Try again shortly.",
    )
    .into_response();
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, wait.max(1).into());
    response
}

pub async fn limit(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let limiter = &state.limiter;
    if crate::is_health(request.uri().path()) {
        return next.run(request).await;
    }
    let now = Instant::now();
    if let Err(wait) = limiter.take(0, b"", limiter.limits.total, now) {
        return too_many(wait);
    }
    let path = request.uri().path();
    let credential = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    let client = limiter.client(&request);
    let upload = state.config.shared_uploads
        && request.method() == axum::http::Method::POST
        && path == "/api/v1/events/batch";
    let outcome = if sensitive(path) {
        limiter.take(1, client.as_bytes(), limiter.limits.sensitive, now)
    } else {
        // The address is checked first, so made-up tokens can't each claim a new bucket faster than it allows.
        limiter
            .take(
                if upload { 4 } else { 2 },
                client.as_bytes(),
                limiter.limits.client,
                now,
            )
            .and_then(|_| match credential {
                Some(token) => limiter
                    .take(3, token.as_bytes(), limiter.limits.credential, now)
                    .inspect_err(|_| {
                        // A single throttled recorder must not exhaust every other
                        // recorder's network reservation while backing off.
                        if upload {
                            limiter.release_upload(&client);
                        }
                    }),
                None => Ok(()),
            })
    };
    match outcome {
        Ok(()) => {
            let response = next.run(request).await;
            if upload && response.status() == StatusCode::ACCEPTED {
                limiter.release_upload(&client);
            }
            response
        }
        Err(wait) => too_many(wait),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn an_ack_returns_only_the_shared_upload_reservation() {
        let mut limits = Limits::default();
        limits.client.burst = 1.0;
        let l = Limiter::new(limits, ClientAddress::Peer);
        let now = Instant::now();
        for k in [2, 3, 4] {
            l.take(k, b"wifi", limits.client, now).unwrap();
        }
        for _ in 0..500 {
            assert!(l.take(4, b"wifi", limits.client, now).is_err());
            l.release_upload("wifi");
            l.take(4, b"wifi", limits.client, now).unwrap();
        }
        for k in [2, 3] {
            assert!(l.take(k, b"wifi", limits.client, now).is_err());
        }
    }

    #[test]
    fn buckets_refill_and_stay_separate() {
        let limiter = Limiter::new(Limits::default(), ClientAddress::Peer);
        let rate = Rate {
            per_second: 1.0,
            burst: 2.0,
        };
        let start = Instant::now();
        assert!(limiter.take(1, b"a", rate, start).is_ok());
        assert!(limiter.take(1, b"a", rate, start).is_ok());
        assert_eq!(limiter.take(1, b"a", rate, start), Err(1));
        assert!(
            limiter.take(1, b"b", rate, start).is_ok(),
            "another visitor has its own bucket"
        );
        assert!(
            limiter.take(2, b"a", rate, start).is_ok(),
            "another class too"
        );
        assert!(
            limiter
                .take(1, b"a", rate, start + Duration::from_secs(1))
                .is_ok()
        );
    }

    #[test]
    fn a_client_cannot_choose_its_address_behind_a_proxy() {
        use axum::body::Body;
        use axum::http::Request as HttpRequest;
        // Google's front end appends the address it saw to whatever the client sent, so the last entry is the
        // client's real address, and any address the client wrote first is ignored.
        let forwarded = Limiter::new(Limits::default(), ClientAddress::Forwarded);
        let one_header = HttpRequest::builder()
            .header("x-forwarded-for", "6.6.6.6, 203.0.113.7")
            .body(Body::empty())
            .unwrap();
        assert_eq!(forwarded.client(&one_header), "203.0.113.7");
        let two_headers = HttpRequest::builder()
            .header("x-forwarded-for", "6.6.6.6")
            .header("x-forwarded-for", "203.0.113.7")
            .body(Body::empty())
            .unwrap();
        assert_eq!(forwarded.client(&two_headers), "203.0.113.7");
        // Without a proxy the TCP peer is the only address, and a header the client wrote is never used.
        let peer = Limiter::new(Limits::default(), ClientAddress::Peer);
        let mut direct = HttpRequest::builder()
            .header("x-forwarded-for", "6.6.6.6")
            .body(Body::empty())
            .unwrap();
        direct
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([198, 51, 100, 9], 443))));
        assert_eq!(peer.client(&direct), "198.51.100.9");
    }
}
