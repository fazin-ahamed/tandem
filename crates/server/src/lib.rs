// SPDX-License-Identifier: AGPL-3.0-only
//! Tandem's API server (PRD v3 section 16). Programs read hours through OAuth and keep their own workflow, or review
//! here (`review`), which reads the official count and never changes it.

pub mod access_log;
pub mod accounts;
pub mod auth;
pub mod breakdown;
pub mod cache;
pub mod checkpoints;
pub mod checks;
mod cloud;
pub mod compat;
mod delegation;
pub mod error;
pub mod evidence_requests;
pub mod export;
pub mod gcs;
pub mod hackclub;
pub mod ingest;
pub mod integrations;
pub mod journal;
pub mod leaderboard;
pub mod learning;
pub mod limits;
pub mod memory;
pub mod models;
pub mod oauth;
pub mod ops;
pub mod overview;
pub mod problems;
mod projection;
pub mod reconcile;
pub mod research;
pub mod retention;
pub mod review;
pub mod shadow;
pub mod stream;
pub mod time;
pub mod time_learning;
pub mod tracker_board;
pub mod webhooks;

use axum::Router;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use sqlx::PgPool;
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use tandem_engine::{Approval, Policy};
use tower_http::services::{ServeDir, ServeFile};
use utoipa::OpenApi;
use utoipa::openapi::security::{ApiKey, ApiKeyValue, HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

/// The migrations in the repository's `migrations/` folder, embedded in the binary.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

// Nest keeps the original host for installed clients and the registered Hack Club callback.
const NEST_APP: &str = "https://app.tandem.fazin.surf";
const NEST_SITE: &str = "https://tandem.fazin.surf";

#[derive(Debug)]
pub struct Config {
    /// The public origin, such as https://app.tandem.fazin.surf. Cookies and request checks are bound to it.
    pub origin: String,
    pub policy: Policy,
    pub limits: limits::Limits,
    /// Where each request's client address comes from. Use `Forwarded` only behind a proxy that appends it.
    pub client_address: limits::ClientAddress,
    /// Reuse address capacity for accepted recorder batches on shared networks.
    pub shared_uploads: bool,
    /// Lets webhooks reach this computer over plain http. For tests only; the command line never sets it.
    pub webhooks_allow_local: bool,
    /// Only disposable pilot servers opt in. A pin freezes its rule, even if the server later changes.
    pub scoped_review_pilot: bool,
    /// For a server without its own worker, such as one that sleeps between requests: a read recalculates what the
    /// member has waiting, and new uploads tell open dashboards to read again.
    pub recompute_on_read: bool,
    /// The built dashboard to serve beside the API, so both share one origin.
    pub dashboard: Option<std::path::PathBuf>,
    /// Sign in with Hack Club. None turns its routes off.
    pub hackclub: Option<hackclub::Settings>,
    /// Hack Club's public list of approved projects, which reviews check against. None leaves it out.
    pub ships_url: Option<String>,
    /// Where repositories of sent projects are read. None leaves that check out.
    pub github: Option<checks::github::Settings>,
    /// The handles allowed to read `/api/v1/ops/`. Empty by default, which is the same as saying nobody: a
    /// deployment has to name its operators on purpose (`TANDEM_OPERATORS`).
    pub operators: Vec<String>,
    /// Stores every link of a member's evidence graph, for studying the graph itself. Off by default: the links
    /// are most of a database, no route reads them, and the same events build the same graph again
    /// (`TANDEM_KEEP_GRAPH_EDGES`).
    pub keep_graph_edges: bool,
    /// How often a member's whole history is replayed. Between replays the published figure is resumed from a
    /// checkpoint and the owner-only experiments wait. Zero replays everything every time
    /// (`TANDEM_FULL_REPLAY_SECONDS`).
    /// Keep the stored experiment up to date only for members who opened it this recently. None keeps it for
    /// everyone.
    pub experiments_idle_after: Option<std::time::Duration>,
    pub full_replay_every: std::time::Duration,
    /// How long new input waits before its member is recounted, unless someone reads their figures first.
    pub recount_after: std::time::Duration,
    /// Lets a model nobody approved set the published figure, for trying the mechanism out. Only ever true on a
    /// server reachable from its own machine alone.
    pub unapproved_official: bool,
}

impl Config {
    /// Whether a release may set the figure programs read.
    pub fn may_publish(&self, bundle: &tandem_research::bundle::VerifiedBundle) -> bool {
        bundle.representative() || self.unapproved_official
    }
}

impl Config {
    pub fn new(origin: &str, policy: Policy) -> anyhow::Result<Self> {
        let url = url::Url::parse(origin)?;
        let canonical = url.origin().ascii_serialization();
        anyhow::ensure!(
            canonical == origin,
            "TANDEM_ORIGIN must be an origin such as https://app.example.com"
        );
        let local = url.scheme() == "http" && url.host_str() == Some("127.0.0.1");
        anyhow::ensure!(
            url.scheme() == "https" || local,
            "TANDEM_ORIGIN must use https, or http://127.0.0.1 for development"
        );
        // A shadow policy is a proposal; publishing it would redefine what an hour means.
        anyhow::ensure!(
            policy.approval != Approval::Shadow,
            "policy {} is shadow-only and can't be published",
            policy.id
        );
        Ok(Config {
            origin: canonical,
            policy,
            limits: limits::Limits::default(),
            client_address: limits::ClientAddress::Peer,
            shared_uploads: false,
            webhooks_allow_local: false,
            scoped_review_pilot: false,
            recompute_on_read: false,
            dashboard: None,
            hackclub: None,
            ships_url: None,
            github: None,
            operators: Vec::new(),
            keep_graph_edges: false,
            experiments_idle_after: None,
            full_replay_every: std::time::Duration::ZERO,
            recount_after: reconcile::DEBOUNCE,
            unapproved_official: false,
        })
    }

    pub fn host(&self) -> &str {
        self.origin.split_once("://").map_or("", |(_, host)| host)
    }

    fn public_origin(&self) -> &str {
        if self.origin == NEST_APP {
            NEST_SITE
        } else {
            &self.origin
        }
    }

    fn request_origin(&self, headers: &HeaderMap) -> Option<&str> {
        match headers.get(header::HOST)?.to_str().ok()? {
            host if host == self.host() => Some(&self.origin),
            "tandem.fazin.surf" if self.origin == NEST_APP => Some(NEST_SITE),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub config: Arc<Config>,
    pub revisions: stream::Revisions,
    pub limiter: Arc<limits::Limiter>,
    /// Where account deletions are recorded outside the database. See `journal`.
    pub journal: Option<journal::Journal>,
    /// Hack Club sign-in, with its cached discovery document and keys. None when it's off.
    pub hackclub: Option<Arc<hackclub::Provider>>,
    /// Reads public pages for the review checks.
    pub web: reqwest::Client,
    /// The signed model release in service, if one is configured. See `models`.
    pub models: models::Models,
    /// Experimental figures computed on request. See `cache`.
    pub experimental: Arc<shadow::ExperimentalCache>,
    /// Everyone's hours together, as last worked out. See `tracker_board`.
    pub tracker_board: Arc<tracker_board::Kept>,
}

impl AppState {
    pub fn new(db: PgPool, config: Config) -> Self {
        // Outbound TLS uses the same ring provider as the database connection. A second install is a no-op.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let limiter = limits::Limiter::new(config.limits, config.client_address);
        let hackclub = config
            .hackclub
            .clone()
            .map(|settings| Arc::new(hackclub::Provider::new(settings)));
        AppState {
            db,
            config: Arc::new(config),
            revisions: stream::Revisions::new(),
            limiter: Arc::new(limiter),
            journal: None,
            hackclub,
            web: checks::web(),
            models: models::Models::default(),
            experimental: Arc::default(),
            tracker_board: Arc::default(),
        }
    }
}

#[derive(OpenApi)]
#[openapi(info(
    title = "Tandem API",
    description = "One computed productive-time figure per project, with evidence on request.",
    license(name = "AGPL-3.0-only")
))]
struct Doc;

/// The router and the OpenAPI document generated from the same route list, so they can't drift apart.
pub fn api() -> (Router<AppState>, utoipa::openapi::OpenApi) {
    let (router, mut doc) = OpenApiRouter::with_openapi(Doc::openapi())
        .routes(routes!(accounts::login))
        .routes(routes!(accounts::logout))
        .routes(routes!(accounts::methods))
        .routes(routes!(hackclub::start))
        .routes(routes!(hackclub::callback))
        .routes(routes!(hackclub::unlink))
        .routes(routes!(accounts::me, accounts::update_me))
        .routes(routes!(accounts::change_handle))
        .routes(routes!(accounts::devices))
        .routes(routes!(accounts::pairing_code))
        .routes(routes!(accounts::browser_code))
        .routes(routes!(accounts::register))
        .routes(routes!(accounts::revoke_device))
        .routes(routes!(accounts::projects, accounts::create_project))
        .routes(routes!(accounts::project, accounts::update_project))
        .routes(routes!(accounts::link_repo))
        .routes(routes!(accounts::public_profile))
        .routes(routes!(accounts::export))
        .routes(routes!(accounts::delete_account))
        .routes(routes!(leaderboard::board))
        .routes(routes!(leaderboard::join))
        .routes(routes!(research::scenarios))
        .routes(routes!(research::contribution_schema))
        .routes(routes!(research::preferences, research::choose))
        .routes(routes!(research::contribute))
        .routes(routes!(ingest::batch, ingest::limits, ingest::set_limits))
        .routes(routes!(time::all_time))
        .routes(routes!(time::all_days))
        .routes(routes!(time::project_time))
        .routes(routes!(time::project_days))
        .routes(routes!(time::project_evidence))
        .routes(routes!(time::project_analytics))
        .routes(routes!(shadow::experimental_time))
        .routes(routes!(time::list_measurements, time::create_measurement))
        .routes(routes!(time::get_measurement))
        .routes(routes!(time::measurement_evidence))
        .routes(routes!(evidence_requests::create_evidence_request))
        .routes(routes!(evidence_requests::read_evidence_request))
        .routes(routes!(evidence_requests::list_evidence_requests))
        .routes(routes!(evidence_requests::decide_evidence_request))
        .routes(routes!(breakdown::breakdown))
        .routes(routes!(access_log::access_log))
        .routes(routes!(integrations::integrations))
        .routes(routes!(learning::status, learning::participate))
        .routes(routes!(time_learning::review, time_learning::answer))
        .routes(routes!(oauth::apps, oauth::create_app))
        .routes(routes!(oauth::delete_app))
        .routes(routes!(oauth::consent, oauth::decide))
        .routes(routes!(oauth::token))
        .routes(routes!(oauth::revoke))
        .routes(routes!(oauth::grants))
        .routes(routes!(oauth::revoke_grant))
        .routes(routes!(stream::stream))
        .routes(routes!(overview::overview))
        .routes(routes!(overview::timeline))
        .routes(routes!(problems::problem_loops))
        .routes(routes!(cloud::agent_key))
        .routes(routes!(cloud::agent_run))
        .routes(routes!(compat::create_key))
        .routes(routes!(compat::heartbeat))
        .routes(routes!(compat::bulk))
        .routes(routes!(compat::today))
        .routes(routes!(compat::this_user))
        .routes(routes!(compat::day_summaries))
        .routes(routes!(compat::project_totals))
        .routes(routes!(compat::category_stats))
        .routes(routes!(compat::day_durations))
        .routes(routes!(compat::day_heartbeats))
        .routes(routes!(compat::lifetime_total))
        .routes(routes!(webhooks::list, webhooks::create))
        .routes(routes!(webhooks::remove))
        .routes(routes!(webhooks::ping))
        .routes(routes!(webhooks::deliveries))
        .routes(routes!(webhooks::resend))
        .routes(routes!(review::programs, review::create_program))
        .routes(routes!(review::update_program))
        .routes(routes!(review::team, review::set_member))
        .routes(routes!(review::remove_member))
        .routes(routes!(review::preview))
        .routes(routes!(review::sent, review::send))
        .routes(routes!(review::sent_one, review::take_back))
        .routes(routes!(review::send_again))
        .routes(routes!(review::reply))
        .routes(routes!(review::evidence))
        .routes(routes!(review::queue))
        .routes(routes!(review::case))
        .routes(routes!(review::give_answer))
        .routes(routes!(review::undo))
        // The operator surface. Every route here checks the handle against `Config::operators` itself, so an
        // empty list - the default - is the same as the routes not existing.
        .routes(routes!(ops::health))
        .routes(routes!(ops::coverage))
        .routes(routes!(ops::research))
        .routes(routes!(ops::set_hold))
        .split_for_parts();
    let router = router.merge(compat::aliases());
    let components = doc.components.get_or_insert_default();
    components.add_security_scheme(
        "session",
        SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::new(auth::SESSION_COOKIE))),
    );
    components.add_security_scheme(
        "device",
        SecurityScheme::Http(HttpBuilder::new().scheme(HttpAuthScheme::Bearer).build()),
    );
    components.add_security_scheme(
        "agent",
        SecurityScheme::Http(HttpBuilder::new().scheme(HttpAuthScheme::Bearer).build()),
    );
    components.add_security_scheme(
        "wakatime",
        SecurityScheme::Http(HttpBuilder::new().scheme(HttpAuthScheme::Basic).build()),
    );
    components.add_security_scheme(
        "oauth",
        SecurityScheme::Http(HttpBuilder::new().scheme(HttpAuthScheme::Bearer).build()),
    );
    (router, doc)
}

/// Content security for the dashboard's pages. Its build adds a stricter policy listing the exact scripts.
const PAGE_CSP: &str =
    "frame-ancestors 'none'; base-uri 'self'; object-src 'none'; form-action 'self'";

/// The dashboard's built files, with the app shell answering every other path.
fn dashboard(dir: &Path) -> Router<AppState> {
    // A copy the build compressed is sent to a browser that accepts it.
    let shell = ServeFile::new(dir.join("200.html"))
        .precompressed_br()
        .precompressed_gzip();
    let files = ServeDir::new(dir)
        .precompressed_br()
        .precompressed_gzip()
        .fallback(shell);
    // Some pages have a start file of their own, such as sessions.html for /sessions.
    let own: Arc<HashSet<String>> = Arc::new(
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|file| Some(file.file_name().to_str()?.strip_suffix(".html")?.to_owned()))
            .collect(),
    );
    Router::new()
        .fallback_service(files)
        .layer(middleware::from_fn(page_headers))
        .layer(middleware::from_fn(
            move |mut request: Request, next: Next| {
                let own = own.clone();
                async move {
                    let path = request.uri().path().trim_start_matches('/');
                    if own.contains(path)
                        && let Ok(uri) = format!("/{path}.html").parse()
                    {
                        *request.uri_mut() = uri;
                    }
                    next.run(request).await
                }
            },
        ))
}

async fn page_headers(request: Request, next: Next) -> Response {
    // Build files under _app/immutable are named by their contents, so they never change.
    let immutable = request.uri().path().starts_with("/_app/immutable/");
    let mut response = next.run(request).await;
    let cache = if immutable && response.status().is_success() {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(PAGE_CSP),
    );
    response
}

/// The whole application, ready to serve.
pub fn app(state: AppState) -> Router {
    let (router, doc) = api();
    let doc = doc.to_json().expect("the OpenAPI document serializes");
    let router = match &state.config.dashboard {
        Some(dir) => router
            .route(
                "/api/{*rest}",
                any(|| async { error::Problem::not_found() }),
            )
            .fallback_service(dashboard(dir).with_state(state.clone())),
        None => router,
    };
    router
        .route(
            "/api/v1/openapi.json",
            get(move || async move { ([(header::CONTENT_TYPE, "application/json")], doc) }),
        )
        // Cloud Run's front end keeps /healthz to itself on run.app addresses, so deployments check /health.
        .route("/health", get(health))
        .route("/healthz", get(health))
        .route(tracker_board::PATH, get(tracker_board::show))
        .layer(DefaultBodyLimit::max(1 << 20))
        .layer(middleware::from_fn_with_state(state.clone(), limits::limit))
        .layer(middleware::from_fn_with_state(state.clone(), guard))
        .with_state(state)
}

pub(crate) fn is_health(path: &str) -> bool {
    matches!(path, "/health" | "/healthz")
}

async fn health(State(state): State<AppState>) -> Response {
    match sqlx::query("SELECT 1").execute(&state.db).await {
        Ok(_) => {
            let mut response = "ok".into_response();
            // Verify that the running API, independently of cached dashboard assets,
            // has actually picked up the published bundle.
            if let Some(sha) = option_env!("GITHUB_SHA")
                && sha.len() == 40
                && sha.bytes().all(|b| b.is_ascii_hexdigit())
            {
                response
                    .headers_mut()
                    .insert("x-tandem-revision", HeaderValue::from_static(sha));
            }
            response
        }
        Err(_) => axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

/// Use the same host for routing, session origin checks and sign-in callbacks.
async fn guard(State(state): State<AppState>, mut request: Request, next: Next) -> Response {
    if !request.headers().contains_key(header::HOST)
        && let Some(authority) = request.uri().authority()
        && let Ok(host) = HeaderValue::from_str(authority.as_str())
    {
        request.headers_mut().insert(header::HOST, host);
    }
    if state.config.request_origin(request.headers()).is_none() && !is_health(request.uri().path())
    {
        return error::Problem::bad_request("Unrecognized host.").into_response();
    }
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    let mut set = |name: HeaderName, value: &'static str| {
        headers
            .entry(name)
            .or_insert(HeaderValue::from_static(value));
    };
    set(header::CACHE_CONTROL, "no-store");
    set(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    set(header::REFERRER_POLICY, "same-origin");
    set(
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'; frame-ancestors 'none'; base-uri 'none'",
    );
    if state.config.origin.starts_with("https://") {
        set(header::STRICT_TRANSPORT_SECURITY, "max-age=31536000");
    }
    response
}
