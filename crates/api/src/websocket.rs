//! WebSocket handlers for real-time updates.

use crate::auth::WS_PROTOCOL;
use crate::state::AppState;
use axum::{
    extract::{
        State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    response::Response,
};
use futures::{SinkExt, StreamExt};
use serde::Serialize;
use std::time::Duration;
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::time::interval;
use tracing::{debug, info, warn};

/// Time between pings. Proxies close connections that say nothing.
const PING_INTERVAL: Duration = Duration::from_secs(30);

/// WebSocket handler for position updates.
pub async fn positions_ws(ws: WebSocketUpgrade, State(state): State<AppState>) -> Response {
    let updates = state.subscribe_positions();
    ws.protocols([WS_PROTOCOL])
        .on_upgrade(|socket| forward(socket, updates, "positions"))
}

/// WebSocket handler for alert updates.
pub async fn alerts_ws(ws: WebSocketUpgrade, State(state): State<AppState>) -> Response {
    let alerts = state.subscribe_alerts();
    ws.protocols([WS_PROTOCOL])
        .on_upgrade(|socket| forward(socket, alerts, "alerts"))
}

/// Sends every update to the client, until one of the two leaves.
async fn forward<T: Clone + Serialize>(
    socket: WebSocket,
    mut updates: broadcast::Receiver<T>,
    channel: &'static str,
) {
    info!(channel, "WebSocket client connected");
    let (mut sender, mut receiver) = socket.split();
    let mut pings = interval(PING_INTERVAL);

    loop {
        let message = tokio::select! {
            update = updates.recv() => match update {
                Ok(update) => match serde_json::to_string(&update) {
                    Ok(text) => Message::Text(text.into()),
                    Err(e) => {
                        warn!(channel, error = %e, "Cannot serialize an update");
                        continue;
                    }
                },
                // A slow client loses the oldest updates, not the connection
                Err(RecvError::Lagged(lost)) => {
                    warn!(channel, lost, "WebSocket client is too slow");
                    continue;
                }
                Err(RecvError::Closed) => break,
            },
            _ = pings.tick() => Message::Ping(Vec::new().into()),
            // Pings are answered by axum. Anything else from the client is ignored
            received = receiver.next() => match received {
                Some(Ok(Message::Close(_))) | None => break,
                Some(Ok(_)) => continue,
                Some(Err(e)) => {
                    debug!(channel, error = %e, "WebSocket error");
                    break;
                }
            },
        };
        if sender.send(message).await.is_err() {
            break;
        }
    }

    info!(channel, "WebSocket client disconnected");
}
