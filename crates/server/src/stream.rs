// SPDX-License-Identifier: AGPL-3.0-only
//! Server-sent events: only "your figures changed", never the figures or events themselves. PostgreSQL carries
//! the signal, so a separate worker process can publish it.

use crate::AppState;
use crate::auth::Caller;
use crate::error::Result;
use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use sqlx::PgPool;
use sqlx::postgres::PgListener;
use std::convert::Infallible;
use std::time::Duration;
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::{Stream, StreamExt};
use uuid::Uuid;

#[derive(Clone)]
pub struct Revisions(broadcast::Sender<Uuid>);

impl Revisions {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Revisions(broadcast::channel(1024).0)
    }

    /// Forwards PostgreSQL notifications to open streams, reconnecting if the link drops.
    pub async fn listen(self, db: PgPool) {
        loop {
            let listener = async {
                let mut listener = PgListener::connect_with(&db).await?;
                listener.listen("tandem_revision").await?;
                loop {
                    let message = listener.recv().await?;
                    if let Ok(user) = message.payload().parse::<Uuid>() {
                        let _ = self.0.send(user);
                    }
                }
                #[allow(unreachable_code)]
                Ok::<(), sqlx::Error>(())
            };
            if let Err(error) = listener.await {
                tracing::warn!(%error, "revision listener stopped");
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    }
}

#[utoipa::path(get, path = "/api/v1/stream", tag = "hours", responses((status = 200, content_type = "text/event-stream")), security(("session" = [])))]
pub async fn stream(
    State(state): State<AppState>,
    caller: Caller,
) -> Result<Sse<impl Stream<Item = std::result::Result<Event, Infallible>>>> {
    let user = caller.member()?;
    let events =
        BroadcastStream::new(state.revisions.0.subscribe()).filter_map(
            move |message| match message {
                // After falling behind, tell the page to read everything again.
                Ok(changed) if changed == user => {
                    Some(Ok(Event::default().event("revision.changed").data("{}")))
                }
                Ok(_) => None,
                Err(_) => Some(Ok(Event::default().event("revision.changed").data("{}"))),
            },
        );
    Ok(Sse::new(events).keep_alive(KeepAlive::new().interval(Duration::from_secs(20))))
}
