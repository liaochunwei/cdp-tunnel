# CDP Tunnel (Rust 实现)

这是 CDP Tunnel 的 Rust 实现，采用方案 B（控制通道 + 数据通道）并支持 Token 认证。

## 架构

- **Gateway（网关）**: 中央服务器，维护来自客户端的控制连接，并接受来自控制器（如 Puppeteer/Playwright）的数据连接。
- **Client（客户端）**: 本地代理，连接到真实的 Chrome 实例并向网关注册。

## 功能特性

### 连接状态管理
- 每个客户端都有连接状态：`Connected`（已连接）、`Busy`（会话中）
- 通过 `/api/clients` 接口可查看所有客户端的实时状态

### 单会话限制
- 同一个客户端同时只能被一个会话连接
- 如果客户端已在会话中，新的控制器连接将收到 409 Conflict 错误

### 会话超时断开
- **会话**（控制器与客户端之间的数据连接）如果 60 秒内没有任何通信，将自动断开
- 控制通道不受此超时影响，保持长连接
- 每次数据传输（任一方向）都会重置会话的超时计时器
- 会话断开后，客户端状态自动恢复为 `Connected`，可接受新会话

## 前置要求

- 本地已安装 Rust 工具链（`cargo`）
- Google Chrome 已启用远程调试模式运行：
  ```bash
  google-chrome --remote-debugging-port=9222
  ```

## 运行方式

### 1. 启动网关

网关运行在公共服务器上（或本地测试时使用）。需要 token 进行认证。

```bash
cd cdp-tunnel-rust
cargo run --bin gateway -- --bind 0.0.0.0:8080 --token my-secret-token
```

### 2. 启动客户端

客户端与 Chrome 浏览器运行在同一台机器上。它连接到网关和本地 Chrome 实例。

```bash
cd cdp-tunnel-rust
cargo run --bin client -- \
  --gateway ws://127.0.0.1:8080 \
  --token my-secret-token \
  --client-id my-pc-1 \
  --chrome http://127.0.0.1:9222
```

### 3. 使用 Puppeteer / Playwright 连接

现在可以将自动化脚本连接到网关。网关会将 CDP 流量路由到正确的客户端。

```bash
agent-browser --cdp ws://127.0.0.1:8080/devtools/browser/my-pc-1?token=my-secret-token
```

```javascript
const puppeteer = require('puppeteer-core');

(async () => {
  // 连接到网关，指定目标 client_id 和认证 token
  const browserWSEndpoint = 'ws://127.0.0.1:8080/devtools/browser/my-pc-1?token=my-secret-token';

  const browser = await puppeteer.connect({ browserWSEndpoint });
  const page = await browser.newPage();
  await page.goto('https://example.com');
  console.log(await page.title());
  await browser.close();
})();
```

## API 接口

- `GET /api/clients`: 列出所有已连接的客户端及其状态
  - 返回字段包括：`client_id`, `description`, `browser_version`, `ws_url`, `connection_status`
- `WS /control?token={token}&client_id={id}`: 客户端控制通道（保持长连接，不受超时影响）
- `WS /devtools/browser/{client_id}?token={token}`: 控制器入口点
  - 如果客户端已在会话中，返回 409 Conflict
  - 会话 60 秒无通信自动断开
- `WS /data/{session_id}?token={token}`: 客户端数据通道（动态创建）

## 连接状态说明

| 状态 | 说明 |
|------|------|
| `Connected` | 客户端已连接，可接受新会话 |
| `Busy` | 客户端正在会话中，暂时不可用 |

## 会话超时机制

- **超时对象**: 仅针对会话（控制器 ↔ 客户端的数据连接）
- **控制通道**: 控制通道（客户端 ↔ 网关）不受影响，保持长连接
- **超时时间**: 60 秒无通信则断开会话
- **活动检测**: 双向数据传输都会重置超时计时器
- **超时后果**: 
  - 会话断开
  - 客户端状态恢复为 `Connected`
  - 控制器可重新连接
