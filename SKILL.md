---
name: browser-cdp-tunnel
description: Enable AI agents to remotely control browsers through the CDP Tunnel gateway infrastructure. This skill provides a complete workflow for discovering available browser instances, considering connection status, and establishing CDP connections. Supports both server-managed and user-managed deployment models.
assign_when: When you need to automate browser operations on remote machines; When the user mentions browser automation, web scraping, or remote browser control or need to connect to a specific browser instance by criteria (e.g., client_id, location, connection_status)
---

# SKILL: Browser Automation via CDP Tunnel

## Purpose
Enable AI agents to remotely control browsers through the CDP Tunnel gateway infrastructure. This skill provides a complete workflow for discovering available browser instances (considering their connection status), and establishing CDP connections. Supports both server-managed Gateway deployment and user-managed client registration.

## When to Use
- When you need to automate browser operations on remote machines
- When working with distributed browser pools managed by CDP Tunnel
- When the user mentions browser automation, web scraping, or remote browser control
- When you need to connect to a specific browser instance by criteria (e.g., client_id, location, connection_status)
- When deploying the Gateway on a server or guiding users to run it locally
- When instructing users to register their local browsers as clients

## Prerequisites

### 1. Configuration Required
Before using this skill, you MUST obtain from the user:
- `AB_GATEWAY_HOST`: The Gateway URL of manage browser connect (e.g., `gateway.example.com:8080` or `ws://gateway.example.com:8080`)
- `AB_GATEWAY_TOKEN`: Authentication token for the gateway

### 2. Client Registration Fields
When clients register with the gateway, they provide:
- `client_id`: Unique identifier for the client
- `description`: Human-readable description of the client (e.g., "Office Desktop - Chrome", "Mobile Test Device")
- `browser_version`: Browser version string (automatically detected by client)
- `connection_status`: Current status - `Connected` (available) or `Busy` (in session)

### 3. Available Tools
This skill requires the `agent-browser` tool with CDP capability.

## Deployment Models

### Model A: Server-Managed Gateway (Recommended for Production)
The Gateway runs on a centralized server. You (the agent) can deploy and manage it.

**Gateway Setup:**
```bash
cd cdp-tunnel-rust
cargo run --bin gateway -- --bind 0.0.0.0:8080 --token my-secret-token
```

**Or run in background:**
```bash
nohup cargo run --bin gateway -- --bind 0.0.0.0:8080 --token my-secret-token > gateway.log 2>&1 &
```

### Model B: User-Managed Gateway (For Local Testing)
Guide the user to run the Gateway on their local machine:

**Instructions for User:**
1. Ensure Rust toolchain is installed: https://rustup.rs/
2. Clone/build the project: `cargo build --release`
3. Start the Gateway:
   ```bash
   ./target/release/gateway --bind 127.0.0.1:8080 --token <secure-token>
   ```
4. Share the gateway URL and token with you

## Client Registration

Clients connect local Chrome instances to the Gateway. This must run on the same machine as Chrome.

### Prerequisites for Client Machine
- Google Chrome installed
- Chrome started with remote debugging:
  ```bash
  google-chrome --remote-debugging-port=9222
  ```

### Client Registration Instructions (Provide to User)

**Option 1: Using Pre-built Binary**
```bash
# Download from releases or build locally
./cdp-tunnel-client \
  --gateway ws://<GATEWAY_HOST>:8080 \
  --token <GATEWAY_TOKEN> \
  --client-id <UNIQUE_CLIENT_ID> \
  --chrome http://127.0.0.1:9222 \
  --description "Office Desktop Chrome"
```

**Option 2: Using Cargo**
```bash
cd cdp-tunnel-rust
cargo run --bin client -- \
  --gateway ws://<GATEWAY_HOST>:8080 \
  --token <GATEWAY_TOKEN> \
  --client-id <UNIQUE_CLIENT_ID> \
  --chrome http://127.0.0.1:9222 \
  --description "Office Desktop Chrome"
```

### Client Parameters

| Parameter | Required | Description | Example |
|-----------|----------|-------------|---------|
| `--gateway` | Yes | Gateway WebSocket URL | `ws://gateway.example.com:8080` |
| `--token` | Yes | Authentication token | `my-secret-token` |
| `--client-id` | Yes | Unique client identifier | `desktop-pc-1` |
| `--chrome` | Yes | Chrome DevTools URL | `http://127.0.0.1:9222` |
| `--description` | No | Human-readable description | "Office Desktop - Chrome" |
| `--browser-version` | No | Browser version (auto-detected if not provided) | "Chrome/122.0.0" |

## Workflow

### Step 1: Discover Available Browsers

Query the gateway to list all connected browser clients.

**Request:**
```
GET http://{AB_GATEWAY_HOST}/api/clients
Authorization: Bearer {AB_GATEWAY_TOKEN}
```

**Example using curl:**
```bash
curl -H "Authorization: Bearer {AB_GATEWAY_TOKEN}" \
  http://gateway.example.com:8080/api/clients
```

**Expected Response:**
```json
[
  {
    "client_id": "desktop-pc-1",
    "description": "Office Desktop - Chrome",
    "browser_version": "Chrome/122.0.0.0",
    "ws_url": "/devtools/browser/desktop-pc-1",
    "connection_status": "Connected"
  },
  {
    "client_id": "mobile-device-1",
    "description": "iPhone 15 Test Device",
    "browser_version": "Chromium/121.0.0.0",
    "ws_url": "/devtools/browser/mobile-device-1",
    "connection_status": "Busy"
  }
]
```

### Step 2: Select Target Browser (Considering Connection Status)

**CRITICAL:** Only select clients with `connection_status: "Connected"`. Clients with status `Busy` are currently in a session and unavailable.

Based on user requirements or predefined criteria, select the appropriate `description` and `client_id`:

| Selection Criteria | Example description | Status Check |
|--------------------|---------------------|--------------|
| Desktop browser | `Office Desktop - Chrome` | Must be `Connected` |
| Office location | `Office Desktop - Chrome` | Must be `Connected` |
| iPhone | `iPhone 15 Test Device` | Must be `Connected` |

**Filtering Logic:**
```javascript
// Example: Select only available clients
const availableClients = clients.filter(c => c.connection_status === 'Connected');
```

### Step 3: Construct CDP WebSocket URL

Build the CDP connection URL using the selected client_id:

**URL Template:**
```
ws://{AB_GATEWAY_HOST}/devtools/browser/{client_id}?token={AB_GATEWAY_TOKEN}
```

**Examples:**
- WebSocket: `ws://gateway.example.com:8080/devtools/browser/desktop-pc-1?token={AB_GATEWAY_TOKEN}`
- Secure WebSocket: `wss://secure-gateway.example.com/devtools/browser/mobile-device-1?token={AB_GATEWAY_TOKEN}`

### Step 4: Connect via agent-browser

Use the `agent-browser` tool to establish the CDP connection and perform operations.

**MCP Call Format:**
```json
{
  "tool": "agent-browser",
  "action": "connect",
  "params": {
    "cdp_url": "ws://gateway.example.com:8080/devtools/browser/desktop-pc-1?token=my-secret-token",
    "operations": [
      {
        "type": "navigate",
        "url": "https://example.com"
      },
      {
        "type": "screenshot",
        "selector": "body"
      }
    ]
  }
}
```

## Complete Example

### Scenario: Scrape a webpage from an available client

**Given:**
- Gateway: `wss://browser-pool.company.com`
- Token: `prod-token-abc123`
- Target: User wants to use an available desktop browser

**Workflow:**

1. **Query available clients (filter by status):**
   ```bash
   curl -H "Authorization: Bearer prod-token-abc123" \
     https://browser-pool.company.com/api/clients | \
     jq '.[] | select(.connection_status == "Connected")'
   ```

2. **Select appropriate client** (e.g., one with description containing "Desktop")

3. **Verify client is still available (optional but recommended):**
   ```bash
   curl -H "Authorization: Bearer prod-token-abc123" \
     https://browser-pool.company.com/api/clients | \
     jq '.[] | select(.client_id == "desktop-pc-5" and .connection_status == "Connected")'
   ```

4. **Construct CDP URL:**
   ```
   wss://browser-pool.company.com/devtools/browser/desktop-pc-5?token=prod-token-abc123
   ```

5. **Execute browser operations:**
   Use `agent-browser` tool with the constructed CDP URL to:
   - Navigate to target URL
   - Extract data
   - Take screenshots
   - Perform form interactions

## Error Handling

### Common Issues

| Error | Cause | Solution |
|-------|-------|----------|
| `401 Unauthorized` | Invalid or expired token | Verify token with user |
| `404 Not Found` | Client not connected | Check `/api/clients` for available clients |
| `409 Conflict` | Client is already in a session (`Busy`) | Select a different client with `Connected` status |
| `Connection refused` | Gateway unreachable | Verify gateway URL and network connectivity |
| Client offline | Selected client disconnected | Select different client from available list |
| Session timeout | 60 seconds of inactivity | Reconnect and continue operations |

### Retry Strategy
- If client connection fails with `409 Conflict`, query `/api/clients` again and select a `Connected` client
- If client connection fails with `404`, query `/api/clients` to get fresh status
- Implement exponential backoff for reconnection attempts
- Fall back to alternative clients if primary is unavailable

## Best Practices

1. **Always check connection_status** - Only attempt to connect to clients with `Connected` status
2. **Filter out Busy clients** before presenting options to users or making automatic selections
3. **Always verify client availability** before attempting connection
4. **Handle 409 Conflict gracefully** - automatically select another available client
5. **Cache the client list** briefly to avoid excessive API calls
6. **Handle disconnections gracefully** - browsers may restart or network may fluctuate
7. **Log client_id and connection_status** used for audit and debugging purposes
8. **Respect rate limits** on the gateway API
9. **Inform users about session timeout** - sessions auto-close after 60s inactivity

## Integration with agent-browser Tool

The `agent-browser` tool should support the following operations via CDP:

- `navigate`: Load a URL
- `click`: Click an element
- `type`: Input text
- `screenshot`: Capture page or element
- `evaluate`: Execute JavaScript
- `wait`: Wait for selector or timeout
- `scroll`: Scroll page
- `extract`: Extract data via selectors

All operations use the CDP WebSocket URL constructed as described above.

## Configuration Summary

| Variable | Required | Description | Example |
|----------|----------|-------------|---------|
| `AB_GATEWAY_HOST` | Yes | Browser control gateway | `gateway.example.com:8080` |
| `AB_GATEWAY_TOKEN` | Yes | Authentication token | `secret-token-xyz789` |
| `TARGET_CLIENT_ID` | No* | Specific client to use | `desktop-pc-1` |

*If not specified, agent should query `/api/clients`, filter by `connection_status: "Connected"`, and select based on criteria or ask user.

## Quick Reference: Client Registration Command

When instructing users to register their browser:

```bash
# Replace these values:
# - GATEWAY_HOST: Your gateway host (e.g., gateway.example.com:8080)
# - GATEWAY_TOKEN: The authentication token
# - CLIENT_ID: Unique ID for this machine (e.g., office-pc-1, home-laptop)
# - DESCRIPTION: Human-readable description

cargo run --bin client -- \
  --gateway ws://GATEWAY_HOST \
  --token GATEWAY_TOKEN \
  --client-id CLIENT_ID \
  --chrome http://127.0.0.1:9222 \
  --description "DESCRIPTION"
```
