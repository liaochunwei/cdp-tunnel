use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "action")]
pub enum ControlMessage {
    CreateDataChannel { session_id: String },
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum ConnectionStatus {
    Connected,
    Busy,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ClientInfo {
    pub client_id: String,
    pub description: String,
    pub browser_version: String,
    pub ws_url: String,
    pub connection_status: ConnectionStatus,
}
