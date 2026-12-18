# RustDesk MQTT 文件控制器

通过 MQTT 向安卓被控端下发指令，修改设备本地文件。FastAPI 提供 HTTP 接口，`web/` 目录为后续 Web 界面预留。

## 链路

```
HTTP 请求 ──> FastAPI ──Publish──> MQTT Broker ──Subscribe──> 安卓 mqtt_agent ──> 本地文件
                  ^                                              |
                  └──────────────── ACK (ack topic) ─────────────┘
```

## 启动

```bash
cd controller
python -m pip install -r requirements.txt
MQTT_BROKER=192.168.1.10 MQTT_TOPIC=rustdesk/agent/cmd \
API_TOKEN=your-token uvicorn server:app --host 0.0.0.0 --port 8000
```

环境变量：

| 变量 | 默认 | 说明 |
|---|---|---|
| `MQTT_BROKER` | `127.0.0.1` | Broker 地址 |
| `MQTT_PORT` | `1883` | Broker 端口 |
| `MQTT_USER` / `MQTT_PASSWORD` | 空 | Broker 鉴权 |
| `MQTT_TOPIC` | `rustdesk/agent/cmd` | 指令主题前缀 |
| `API_TOKEN` | 空 | HTTP 接口口令（非空时校验） |
| `ACK_TIMEOUT` | `15` | 等待设备 ACK 的秒数 |

## 接口

- `GET /api/health` — 健康检查
- `GET /api/devices` — 在线设备（`status` 主题上报）
- `POST /api/file/write` — 写文本/XML：`path`、`content`、`encoding`、`token`
- `POST /api/file/upload` — multipart 文件上传：`path`、`token`、`file`
- `POST /api/file/read` — 读文件（返回 base64）
- `POST /api/file/delete` — 删除文件
- `POST /api/dir/create` / `POST /api/dir/list` — 目录操作
- `POST /api/command` — 通用指令：`action` + `payload_json`

每个请求会发布一条带 `id` 的指令，并等待设备回 ACK（超时 504）。

## 设备端配置

在安卓 App 的 `app_flutter` 目录放 `mqtt_agent.txt`：

```
broker=192.168.1.10
port=1883
user=
password=
topic=rustdesk/agent/cmd
root=/sdcard/Download/rustdesk
```

也可用 RustDesk 配置项（`mqtt-broker`、`mqtt-port`、`mqtt-user`、`mqtt-password`、`mqtt-topic`、`mqtt-root`，优先级更高）。重启被控端服务生效。

设备 ID 用 RustDesk 的 `Config::get_id()`；订阅 `{topic}`，ACK 发到 `{topic}/ack/{device_id}`，在线状态（LWT）发到 `{topic}/status/{device_id}`。

## 指令格式

```json
{"type":"command","id":"uuid","action":"write_file","path":"config/app.xml","content_b64":"...","version":"1"}
```

支持的 `action`：`write_file`、`append_file`、`create_dir`、`delete_file`、`delete_dir`、`rename`、`read_file`、`list_dir`、`ping`。

## 安全提示

- 文件路径被限制在设备端 `root` 内，禁止 `..` 和绝对路径。
- 传输为明文 MQTT，跨公网请使用 TLS（Broker 开 8883，设备端改为 TLS 连接）。
- 仅在你拥有或已明确授权的设备上使用。
