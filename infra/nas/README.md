# DashBeam Server（NAS 轻量版）

面向个人 NAS / 家庭服务器的无界面 `dashbeam-server` 容器镜像。

- **无需域名、无需 SSL、无需自建 Relay**：默认使用内置公共 Relay，局域网内优先走 mDNS + UDP P2P 直连。
- **数据持久化**：`/data` 下保存设备身份密钥（`identity.key`）、已配对设备（`paired-devices.json`）、传输历史（`transfer-history.json`）及收件箱（`inbox/<设备名>/`）。
- **零信任默认策略**：
  - 未配对设备在 QUIC 握手层直接拒绝（`PairedOnly`）。
  - 新配对设备默认 `trusted: false`，发来的文件会进入 Web 管理页“待确认”队列。
  - 在 Web 管理页开启「信任」后，该设备发送的文件才会自动接收并落盘到 `/data/inbox/<设备名>/`。
- **离线局域网 Web 管理页**：`http://<NAS-IP>:8080`，纯原生 HTML/SVG，无任何外部 CDN/JS/字体依赖。

## 快速部署（Docker Compose）

1. 在 NAS 上新建目录（例如 `/volume1/docker/dashbeam`），放入本目录下的 `docker-compose.yml`。
2. 在同目录创建 `.env` 文件，写入至少 16 位的管理令牌：

```bash
echo "DASHBEAM_WEB_TOKEN=$(openssl rand -hex 16)" > .env
```

3. 启动服务：

```bash
docker compose up -d
```

4. 浏览器打开 `http://<NAS-IP>:8080`，输入 `DASHBEAM_WEB_TOKEN` 登录：
   - 点击「打开配对窗口」，用手机 / 桌面端 DashBeam 扫码或粘贴配对票据完成配对。
   - 若使用较长的自定义 Relay 票据（超过二维码 Version 9-L 230 字节上限），界面会自动提示改用复制按钮粘贴配对码。
   - 在「已配对设备」中确认设备名称，开启「信任」即可实现后续文件自动接收。
   - 接收到的文件默认位于 `./data/inbox/<设备名>/`（也可在 `docker-compose.yml` 中把共享目录挂载到 `/data/inbox`）。

## 环境变量

| 变量 | 默认值 | 说明 |
| --- | --- | --- |
| `DASHBEAM_DATA_DIR` | `/data` | 密钥、配对表与历史记录持久化目录 |
| `DASHBEAM_INBOX_DIR` | `/data/inbox` | 文件接收根目录，按 `<设备名>/` 子目录归档 |
| `DASHBEAM_HTTP_BIND` | `0.0.0.0` | Web 管理页监听地址 |
| `DASHBEAM_HTTP_PORT` | `8080` | Web 管理页监听端口 |
| `DASHBEAM_DEVICE_NAME` | 自动生成 | 在客户端中显示的设备名（建议设置为 `Home-NAS` 等） |
| `DASHBEAM_DISCOVERABILITY` | `paired` | 可见性：`paired`（默认）/ `everyone` / `off` |
| `DASHBEAM_PAIR_TTL_SECS` | `300` | 配对窗口时长（秒，范围 `30..=3600`） |
| `DASHBEAM_OPEN_PAIRING_ON_START` | `false` | 启动时是否自动打开配对窗口 |
| `DASHBEAM_WEB_TOKEN` | 无（非 loopback 必填） | Web 管理页访问令牌（至少 16 位；监听非回环地址时强制要求） |
| `DASHBEAM_MAX_RECEIVE_BYTES` | `53687091200`（50 GiB） | 单次接收体积上限（字节），下载开始前校验真实 payload 大小 |
| `DASHBEAM_MIN_FREE_BYTES` | `1073741824`（1 GiB） | 磁盘最小保留剩余空间（字节），不足时拒绝接收 |
| `DASHBEAM_RELAY_URL` | 空（公共 Relay） | 可选自定义 Relay URL |
| `RUST_LOG` | `info` | 日志级别（如 `info` / `debug` / `warn`） |

## 常用运维命令

```bash
# 查看状态与健康检查
docker compose ps
docker compose logs -f dashbeam-server

# 升级到最新镜像
docker compose pull && docker compose up -d
```

## 镜像标签与本地构建

多架构镜像（`linux/amd64` + `linux/arm64`）由 `.github/workflows/docker-server.yml` 自动构建并推送到 `ghcr.io/sz-wuyanzu/dashbeam-server`：

- `:latest` / `:main`：由 `main` 分支构建。
- `:latest` / `:vX.Y.Z` / `:vX.Y`：由 `v*` 发布 tag 构建。
- `:edge` / `:dashbeam-utral`：由开发分支推送构建，不覆盖 `:latest`。

在仓库根目录本地构建：

```bash
docker build -f infra/nas/Dockerfile -t dashbeam-server:local .
```

## 安全建议

- 仅建议在家庭局域网或 Tailscale / WireGuard 等私网内访问 Web 管理页。
- 登录表单通过 `POST /login` 提交并以 `303` 重定向清理 URL，Cookie 使用 `HttpOnly; SameSite=Strict`，写接口启用同源 CSRF 校验。
- 磁盘配额与单次接收上限会在下载串行锁内校验，避免伪造 `total_size` 或并发下载打满磁盘。
- **备份 `./data/identity.key`**：若丢失该密钥，NAS 的 EndpointId 会变化，所有客户端需要重新配对。
- 如镜像为私有仓库，需先在 NAS 上执行 `docker login ghcr.io`。
