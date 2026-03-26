# CDP Tunnel (Rust Implementation)

This is the Rust implementation of the CDP Tunnel using Scheme B (Control Channel + Data Channel) with Token Authentication.

## Architecture

- **Gateway**: A central server that maintains control connections from Clients and accepts data connections from Controllers (like Puppeteer/Playwright).
- **Client**: A local agent that connects to a real Chrome instance and registers with the Gateway.

## Features

### Connection Status Management
- Each client has a connection status: `Connected` (available), `Busy` (in session)
- View real-time status of all clients via the `/api/clients` endpoint

### Single Session Limit
- A client can only be connected by one session at a time
- New controller connections receive a `409 Conflict` error if the client is already busy

### Session Timeout
- The **session** (data connection between controller and client) automatically disconnects after 60 seconds of inactivity
- Control channel is not affected by this timeout and maintains a persistent connection
- Any data transmission (in either direction) resets the session timeout timer
- When the session closes, the client status automatically returns to `Connected` and becomes available for new sessions

## Prerequisites

- Rust toolchain (`cargo`) installed on your local machine.
- Google Chrome running with remote debugging enabled:
  ```bash
  google-chrome --remote-debugging-port=9222
  ```

## How to Run

### 1. Start the Gateway

The Gateway runs on a public server (or locally for testing). It requires a token for authentication.

```bash
cd cdp-tunnel-rust
cargo run --bin gateway -- --bind 0.0.0.0:8080 --token my-secret-token
```

### 2. Start the Client

The Client runs on the same machine as the Chrome browser. It connects to the Gateway and the local Chrome instance.

```bash
cd cdp-tunnel-rust
cargo run --bin client -- \
  --gateway ws://127.0.0.1:8080 \
  --token my-secret-token \
  --client-id my-pc-1 \
  --chrome http://127.0.0.1:9222
```

### 3. Connect with Puppeteer / Playwright

You can now connect your automation script to the Gateway. The Gateway will route the CDP traffic to the correct Client.

```bash
agent-browser --cdp ws://127.0.0.1:8080/devtools/browser/my-pc-1?token=my-secret-token
```

```javascript
const puppeteer = require('puppeteer-core');

(async () => {
  // Connect to the Gateway, specifying the target client_id and the auth token
  const browserWSEndpoint = 'ws://127.0.0.1:8080/devtools/browser/my-pc-1?token=my-secret-token';

  const browser = await puppeteer.connect({ browserWSEndpoint });
  const page = await browser.newPage();
  await page.goto('https://example.com');
  console.log(await page.title());
  await browser.close();
})();
```

## API Endpoints

- `GET /api/clients`: List all connected clients and their status
  - Returns fields: `client_id`, `description`, `browser_version`, `ws_url`, `connection_status`
- `WS /control?token={token}&client_id={id}`: Client control channel (persistent connection, not affected by timeout)
- `WS /devtools/browser/{client_id}?token={token}`: Controller entry point
  - Returns `409 Conflict` if client is already in a session
  - Session automatically disconnects after 60 seconds of inactivity
- `WS /data/{session_id}?token={token}`: Client data channel (dynamically created)

## Connection Status

| Status | Description |
|--------|-------------|
| `Connected` | Client is connected and available for new sessions |
| `Busy` | Client is currently in a session, temporarily unavailable |

## Session Timeout Mechanism

- **Timeout Target**: Only applies to sessions (data connection between controller and client)
- **Control Channel**: Control channel (client ↔ gateway) is not affected and maintains persistent connection
- **Timeout Duration**: Session disconnects after 60 seconds of no communication
- **Activity Detection**: Bidirectional data transmission resets the timeout timer
- **Timeout Consequences**:
  - Session disconnects
  - Client status returns to `Connected`
  - Controller can reconnect
