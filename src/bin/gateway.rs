use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Path, Query, State,
    },
    http::StatusCode,
    response::IntoResponse,
    routing::get,
    Json, Router,
};
use cdp_tunnel::protocol::{ClientInfo, ConnectionStatus, ControlMessage};
use clap::Parser;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::{mpsc, oneshot, watch, RwLock};
use tracing::{info, warn};
use uuid::Uuid;

const SESSION_TIMEOUT_SECS: u64 = 60;

#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
struct Args {
    #[arg(short, long, default_value = "0.0.0.0:8080")]
    bind: String,

    #[arg(short, long, env = "GATEWAY_TOKEN")]
    token: String,
}

#[derive(Clone)]
struct ClientState {
    control_tx: mpsc::Sender<ControlMessage>,
    info: ClientInfo,
    current_session: Option<String>,
}

#[derive(Clone)]
struct AppState {
    token: String,
    clients: Arc<RwLock<HashMap<String, ClientState>>>,
    pending_sessions: Arc<RwLock<HashMap<String, oneshot::Sender<WebSocket>>>>,
}

#[derive(Deserialize)]
struct AuthQuery {
    token: String,
    client_id: Option<String>,
    description: Option<String>,
    browser_version: Option<String>,
}

fn current_timestamp_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    let args = Args::parse();

    let state = AppState {
        token: args.token,
        clients: Arc::new(RwLock::new(HashMap::new())),
        pending_sessions: Arc::new(RwLock::new(HashMap::new())),
    };

    let app = Router::new()
        .route("/api/clients", get(list_clients))
        .route("/control", get(ws_control_handler))
        .route("/data/:session_id", get(ws_data_handler))
        .route("/devtools/browser/:client_id", get(ws_controller_handler))
        .with_state(state);

    info!("Gateway listening on {}", args.bind);
    let listener = tokio::net::TcpListener::bind(&args.bind).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}

async fn list_clients(State(state): State<AppState>) -> impl IntoResponse {
    let clients = state.clients.read().await;
    let list: Vec<ClientInfo> = clients.values().map(|state| state.info.clone()).collect();
    Json(list)
}

async fn ws_control_handler(
    ws: WebSocketUpgrade,
    Query(query): Query<AuthQuery>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    if query.token != state.token {
        return (StatusCode::UNAUTHORIZED, "Invalid token").into_response();
    }
    let client_id = match query.client_id {
        Some(id) => id,
        None => return (StatusCode::BAD_REQUEST, "Missing client_id").into_response(),
    };
    let description = query.description.unwrap_or_default();
    let browser_version = query
        .browser_version
        .unwrap_or_else(|| "Unknown".to_string());

    ws.on_upgrade(move |socket| {
        handle_control_socket(socket, client_id, description, browser_version, state)
    })
}

async fn handle_control_socket(
    mut socket: WebSocket,
    client_id: String,
    description: String,
    browser_version: String,
    state: AppState,
) {
    info!("Client {} connected to control channel", client_id);
    let (tx, mut rx) = mpsc::channel(32);

    {
        let mut clients = state.clients.write().await;
        if clients.contains_key(&client_id) {
            warn!("Client {} reconnected, removing old connection", client_id);
            clients.remove(&client_id);
        }
        clients.insert(
            client_id.clone(),
            ClientState {
                control_tx: tx,
                info: ClientInfo {
                    client_id: client_id.clone(),
                    description: description.clone(),
                    browser_version: browser_version.clone(),
                    ws_url: format!("/devtools/browser/{}", client_id),
                    connection_status: ConnectionStatus::Connected,
                },
                current_session: None,
            },
        );
    }

    let mut ping_interval = tokio::time::interval(std::time::Duration::from_secs(30));

    loop {
        tokio::select! {
            msg = rx.recv() => {
                if let Some(msg) = msg {
                    let text = serde_json::to_string(&msg).unwrap();
                    info!("Send msg {} for {} ", &text, &client_id);
                    if socket.send(Message::Text(text)).await.is_err() {
                        break;
                    }
                } else {
                    break;
                }
            }
            _ = ping_interval.tick() => {
                if socket.send(Message::Ping(vec![])).await.is_err() {
                    break;
                }
            }
            msg = socket.next() => {
                match msg {
                    Some(Ok(Message::Pong(_))) | Some(Ok(Message::Ping(_))) => {}
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(_)) => break,
                    _ => {}
                }
            }
        }
    }

    info!("Client {} disconnected from control channel", client_id);
    state.clients.write().await.remove(&client_id);
}

async fn ws_controller_handler(
    ws: WebSocketUpgrade,
    Path(client_id): Path<String>,
    Query(query): Query<AuthQuery>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    if query.token != state.token {
        return (StatusCode::UNAUTHORIZED, "Invalid token").into_response();
    }

    let control_tx = {
        let clients = state.clients.read().await;
        match clients.get(&client_id) {
            Some(client) => {
                if client.info.connection_status == ConnectionStatus::Busy {
                    return (StatusCode::CONFLICT, "Client is already in a session")
                        .into_response();
                }
                client.control_tx.clone()
            }
            None => return (StatusCode::NOT_FOUND, "Client not found").into_response(),
        }
    };

    let session_id = Uuid::new_v4().to_string();
    let (tx, rx) = oneshot::channel();

    state
        .pending_sessions
        .write()
        .await
        .insert(session_id.clone(), tx);

    {
        let mut clients = state.clients.write().await;
        if let Some(client) = clients.get_mut(&client_id) {
            client.info.connection_status = ConnectionStatus::Busy;
            client.current_session = Some(session_id.clone());
        }
    }

    if control_tx
        .send(ControlMessage::CreateDataChannel {
            session_id: session_id.clone(),
        })
        .await
        .is_err()
    {
        let mut clients = state.clients.write().await;
        if let Some(client) = clients.get_mut(&client_id) {
            client.info.connection_status = ConnectionStatus::Connected;
            client.current_session = None;
        }
        state.pending_sessions.write().await.remove(&session_id);
        return (StatusCode::INTERNAL_SERVER_ERROR, "Client disconnected").into_response();
    }

    ws.on_upgrade(move |controller_socket| {
        handle_controller_socket(controller_socket, client_id, session_id, rx, state)
    })
}

async fn handle_controller_socket(
    controller_socket: WebSocket,
    client_id: String,
    session_id: String,
    rx: oneshot::Receiver<WebSocket>,
    state: AppState,
) {
    info!(
        "Controller waiting for data channel for session {}",
        session_id
    );

    let client_socket = match tokio::time::timeout(std::time::Duration::from_secs(10), rx).await {
        Ok(Ok(socket)) => socket,
        _ => {
            warn!("Timeout waiting for client data channel {}", session_id);
            let mut clients = state.clients.write().await;
            if let Some(client) = clients.get_mut(&client_id) {
                client.info.connection_status = ConnectionStatus::Connected;
                client.current_session = None;
            }
            state.pending_sessions.write().await.remove(&session_id);
            return;
        }
    };

    info!("Data channel established for session {}", session_id);

    let (mut ctrl_tx, mut ctrl_rx) = controller_socket.split();
    let (mut cli_tx, mut cli_rx) = client_socket.split();
    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

    let last_activity = Arc::new(AtomicU64::new(current_timestamp_secs()));
    let last_activity2 = last_activity.clone();
    let last_activity3 = last_activity.clone();

    let session_id2 = session_id.clone();
    let client_to_ctrl = tokio::spawn(async move {
        loop {
            tokio::select! {
                msg = cli_rx.next() => {
                    match msg {
                        Some(Ok(msg)) => {
                            let is_data_message = !matches!(msg, Message::Ping(_) | Message::Pong(_) | Message::Close(_));
                            tracing::debug!("Session {} client->ctrl received: {:?}, is_data: {}", session_id2, msg, is_data_message);
                            if is_data_message {
                                last_activity.store(current_timestamp_secs(), Ordering::SeqCst);
                            }
                            if ctrl_tx.send(msg).await.is_err() {
                                break;
                            }
                        }
                        _ => break,
                    }
                }
                _ = shutdown_rx.changed() => {
                    break;
                }
            }
        }
    });

    let session_id3 = session_id.clone();
    let mut shutdown_rx2 = shutdown_tx.subscribe();
    let ctrl_to_client = tokio::spawn(async move {
        loop {
            tokio::select! {
                msg = ctrl_rx.next() => {
                    match msg {
                        Some(Ok(msg)) => {
                            let is_data_message = !matches!(msg, Message::Ping(_) | Message::Pong(_) | Message::Close(_));
                            tracing::debug!("Session {} ctrl->client received: {:?}, is_data: {}", session_id3, msg, is_data_message);
                            if is_data_message {
                                last_activity2.store(current_timestamp_secs(), Ordering::SeqCst);
                            }
                            if cli_tx.send(msg).await.is_err() {
                                break;
                            }
                        }
                        _ => break,
                    }
                }
                _ = shutdown_rx2.changed() => {
                    break;
                }
            }
        }
    });

    let timeout_check = tokio::spawn(async move {
        let check_interval = tokio::time::Duration::from_secs(1);
        loop {
            tokio::time::sleep(check_interval).await;
            let last = last_activity3.load(Ordering::SeqCst);
            let now = current_timestamp_secs();
            if now - last >= SESSION_TIMEOUT_SECS {
                return Err("timeout");
            }
        }
    });

    let result = tokio::select! {
        _ = client_to_ctrl => Ok(()),
        _ = ctrl_to_client => Ok(()),
        res = timeout_check => res.unwrap_or_else(|_| Err("task panicked")),
    };

    let _ = shutdown_tx.send(true);
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;

    let mut clients = state.clients.write().await;
    if let Some(client) = clients.get_mut(&client_id) {
        client.info.connection_status = ConnectionStatus::Connected;
        client.current_session = None;
    }
    state.pending_sessions.write().await.remove(&session_id);

    if result.is_err() {
        info!("Session {} closed due to inactivity timeout", session_id);
    } else {
        info!("Session {} closed", session_id);
    }
}

async fn ws_data_handler(
    ws: WebSocketUpgrade,
    Path(session_id): Path<String>,
    Query(query): Query<AuthQuery>,
    State(state): State<AppState>,
) -> impl IntoResponse {
    if query.token != state.token {
        return (StatusCode::UNAUTHORIZED, "Invalid token").into_response();
    }

    let tx = {
        let mut pending = state.pending_sessions.write().await;
        match pending.remove(&session_id) {
            Some(tx) => tx,
            None => {
                return (StatusCode::NOT_FOUND, "Session not found or expired").into_response();
            }
        }
    };

    ws.on_upgrade(move |socket| async move {
        let _ = tx.send(socket);
    })
}
