use cdp_tunnel::protocol::ControlMessage;
use clap::Parser;
use futures_util::{SinkExt, StreamExt};
use reqwest::Client as HttpClient;
use serde::Deserialize;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, RwLock};
use tokio::task::JoinHandle;
use tokio::time::sleep;
use tokio_tungstenite::{connect_async, tungstenite::Message};
use tracing::{error, info, warn, Level};
use url::Url;

#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
struct Args {
    #[arg(short, long, env = "GATEWAY_URL", default_value = "ws://127.0.0.1:8080")]
    gateway: String,

    #[arg(short, long, env = "GATEWAY_TOKEN")]
    token: String,

    #[arg(short, long, env = "CLIENT_ID")]
    client_id: String,

    #[arg(short, long, env = "CLIENT_DESCRIPTION", default_value = "")]
    description: String,

    #[arg(long, env = "CHROME_URL", default_value = "http://127.0.0.1:9222")]
    chrome: String,
}

struct ChromeProcessManager {
    chrome_path: String,
    user_data_dir: String,
    port: u16,
    child: Arc<Mutex<Option<Child>>>,
}

impl ChromeProcessManager {
    fn new(chrome_path: String, client_id: String, port: u16) -> Self {
        let home_dir = dirs::home_dir()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| String::from("~"));
        let user_data_dir = format!("{}/aiuser_{}", home_dir, client_id);

        Self {
            chrome_path,
            user_data_dir,
            port,
            child: Arc::new(Mutex::new(None)),
        }
    }

    fn verify_chrome_exists(&self) -> Result<(), String> {
        if !Path::new(&self.chrome_path).exists() {
            return Err(format!(
                "Chromium not found at: {}\nPlease install Chromium to /Applications/Chromium.app",
                self.chrome_path
            ));
        }
        Ok(())
    }

    async fn is_chrome_running(&self) -> bool {
        let url = format!("http://127.0.0.1:{}/json/version", self.port);
        match reqwest::get(&url).await {
            Ok(response) => response.status().is_success(),
            Err(_) => false,
        }
    }

    async fn start_chrome(&self) -> Result<(), String> {
        let child = Command::new(&self.chrome_path)
            .arg(format!("--user-data-dir={}", self.user_data_dir))
            .arg(format!("--remote-debugging-port={}", self.port))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Failed to start Chrome: {}", e))?;

        let mut guard = self.child.lock().await;
        *guard = Some(child);

        sleep(Duration::from_secs(2)).await;

        Ok(())
    }

    async fn stop_chrome(&self) {
        let mut guard = self.child.lock().await;
        if let Some(mut child) = guard.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    async fn run(self: Arc<Self>, _http_client: &HttpClient) {
        if let Err(e) = self.verify_chrome_exists() {
            error!("{}", e);
            std::process::exit(1);
        }

        loop {
            if !self.is_chrome_running().await {
                info!("Chrome not running, starting Chrome...");
                info!("User data dir: {}", self.user_data_dir);
                info!("Remote debugging port: {}", self.port);

                if let Err(e) = self.start_chrome().await {
                    error!("Failed to start Chrome: {}. Retrying in 5s...", e);
                    sleep(Duration::from_secs(5)).await;
                    continue;
                }

                info!("Chrome started successfully");

                let mut attempts = 0;
                loop {
                    if self.is_chrome_running().await {
                        break;
                    }
                    attempts += 1;
                    if attempts >= 10 {
                        error!("Chrome failed to start within timeout, retrying...");
                        self.stop_chrome().await;
                        break;
                    }
                    sleep(Duration::from_millis(500)).await;
                }
            }

            sleep(Duration::from_secs(5)).await;

            let should_restart = {
                let mut guard = self.child.lock().await;
                if let Some(ref mut child) = *guard {
                    match child.try_wait() {
                        Ok(Some(_status)) => {
                            *guard = None;
                            true
                        }
                        Ok(None) => {
                            false
                        }
                        Err(_) => {
                            *guard = None;
                            true
                        }
                    }
                } else {
                    !self.is_chrome_running().await
                }
            };

            if should_restart {
                warn!("Chrome process exited, will restart...");
            }
        }
    }
}

fn parse_port_from_url(url_str: &str) -> Result<u16, String> {
    let url = Url::parse(url_str).map_err(|e| format!("Invalid Chrome URL: {}", e))?;
    let port = url.port().unwrap_or(9222);
    Ok(port)
}

#[derive(Deserialize, Debug)]
struct ChromeVersion {
    #[serde(rename = "Browser")]
    browser: String,
    #[serde(rename = "webSocketDebuggerUrl")]
    web_socket_debugger_url: String,
}

const CHROME_PATH: &str = "/Applications/Chromium.app/Contents/MacOS/Chromium";

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt().with_max_level(Level::INFO).init();
    let args = Args::parse();

    let http_client = HttpClient::new();

    let port = match parse_port_from_url(&args.chrome) {
        Ok(p) => p,
        Err(e) => {
            error!("{}", e);
            std::process::exit(1);
        }
    };

    let chrome_manager = Arc::new(ChromeProcessManager::new(
        CHROME_PATH.to_string(),
        args.client_id.clone(),
        port,
    ));

    let manager_clone = chrome_manager.clone();
    let http_client_clone = http_client.clone();
    tokio::spawn(async move {
        manager_clone.run(&http_client_clone).await;
    });

    sleep(Duration::from_secs(3)).await;

    loop {
        info!("Attempting to connect to Chrome at {}", args.chrome);
        let chrome_info = match get_chrome_ws_url(&http_client, &args.chrome).await {
            Ok(info) => info,
            Err(e) => {
                error!("Failed to get Chrome WS URL: {}. Retrying in 5s...", e);
                sleep(Duration::from_secs(5)).await;
                continue;
            }
        };

        info!("Found Chrome: {}", chrome_info.browser);
        info!("Chrome WS URL: {}", chrome_info.web_socket_debugger_url);

        let control_url = format!(
            "{}/control?token={}&client_id={}&description={}&browser_version={}",
            args.gateway, args.token, args.client_id,
            urlencoding::encode(&args.description),
            urlencoding::encode(&chrome_info.browser)
        );

        info!("Connecting to Gateway Control Channel at {}", args.gateway);
        let (ws_stream, _) = match connect_async(Url::parse(&control_url).unwrap()).await {
            Ok(res) => res,
            Err(e) => {
                error!("Failed to connect to Gateway: {}. Retrying in 5s...", e);
                sleep(Duration::from_secs(5)).await;
                continue;
            }
        };

    info!("Connected to Gateway Control Channel");
    let (mut write, mut read) = ws_stream.split();

    let current_data_channel: Arc<RwLock<Option<JoinHandle<()>>>> = Arc::new(RwLock::new(None));

    while let Some(msg) = read.next().await {
        match msg {
            Ok(Message::Text(text)) => {
                if let Ok(control_msg) = serde_json::from_str::<ControlMessage>(&text) {
                    match control_msg {
                        ControlMessage::CreateDataChannel { session_id } => {
                            info!("Received request to create data channel for session {}", session_id);

                            let mut guard = current_data_channel.write().await;
                            if let Some(old_handle) = guard.take() {
                                info!("Aborting previous data channel");
                                old_handle.abort();
                            }

                            let gateway_url = args.gateway.clone();
                            let token = args.token.clone();
                            let chrome_base_url = args.chrome.clone();
                            let http_client = http_client.clone();
                            let chrome_manager = chrome_manager.clone();

                            let new_handle = tokio::spawn(async move {
                                handle_data_channel(
                                    gateway_url,
                                    token,
                                    session_id,
                                    chrome_base_url,
                                    http_client,
                                    chrome_manager,
                                ).await;
                            });

                            *guard = Some(new_handle);
                        }
                    }
                }
            }
            Ok(Message::Ping(ping)) => {
                let _ = write.send(Message::Pong(ping)).await;
            }
            Ok(Message::Close(_)) | Err(_) => {
                warn!("Control channel closed. Reconnecting...");
                break;
            }
            _ => {}
        }
    }

        sleep(Duration::from_secs(5)).await;
    }
}

async fn get_chrome_ws_url(client: &HttpClient, chrome_base_url: &str) -> Result<ChromeVersion, String> {
    let url = format!("{}/json/version", chrome_base_url);
    let res = client.get(&url).send().await.map_err(|e| e.to_string())?;
    let version: ChromeVersion = res.json().await.map_err(|e| e.to_string())?;
    Ok(version)
}

async fn handle_data_channel(
    gateway_url: String,
    token: String,
    session_id: String,
    chrome_base_url: String,
    http_client: HttpClient,
    _chrome_manager: Arc<ChromeProcessManager>,
) {
    let mut retry_count = 0;
    let max_retries = 3;

    loop {
        if retry_count >= max_retries {
            error!("Failed to establish data channel for session {} after {} retries", session_id, max_retries);
            return;
        }

        let chrome_info = match get_chrome_ws_url(&http_client, &chrome_base_url).await {
            Ok(info) => info,
            Err(e) => {
                error!("Failed to get Chrome WS URL for session {}: {}. Retrying...", session_id, e);
                retry_count += 1;
                sleep(Duration::from_secs(2)).await;
                continue;
            }
        };

        info!("Session {}: Using Chrome {}", session_id, chrome_info.browser);

        let chrome_ws_url = chrome_info.web_socket_debugger_url;
        let (chrome_ws, _) = match connect_async(Url::parse(&chrome_ws_url).unwrap()).await {
            Ok(res) => res,
            Err(e) => {
                error!("Failed to connect to Chrome WS for session {}: {}. Will retry...", session_id, e);
                retry_count += 1;
                sleep(Duration::from_secs(2)).await;
                continue;
            }
        };
        info!("Connected to Chrome WS for session {}", session_id);

        let data_url = format!("{}/data/{}?token={}", gateway_url, session_id, token);
        let (gateway_ws, _) = match connect_async(Url::parse(&data_url).unwrap()).await {
            Ok(res) => res,
            Err(e) => {
                error!("Failed to connect to Gateway Data WS for session {}: {}", session_id, e);
                return;
            }
        };
        info!("Connected to Gateway Data WS for session {}", session_id);

        let (mut gw_tx, mut gw_rx) = gateway_ws.split();
        let (mut ch_tx, mut ch_rx) = chrome_ws.split();

        let gw_to_ch = tokio::spawn(async move {
            while let Some(msg) = gw_rx.next().await {
                if let Ok(msg) = msg {
                    if ch_tx.send(msg).await.is_err() {
                        break;
                    }
                } else {
                    break;
                }
            }
        });

        let ch_to_gw = tokio::spawn(async move {
            while let Some(msg) = ch_rx.next().await {
                if let Ok(msg) = msg {
                    if gw_tx.send(msg).await.is_err() {
                        break;
                    }
                } else {
                    break;
                }
            }
        });

        tokio::select! {
            _ = gw_to_ch => {},
            _ = ch_to_gw => {},
        }

        info!("Data channel for session {} closed", session_id);
        return;
    }
}
