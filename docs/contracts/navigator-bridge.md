# 领航员雷达桥接协议

> 协议版本 1 · 2026-12-19 · 对应 [M2-09](../PLAN.md#m2-09-领航员雷达扩展)

配套模组 `LCMM Navigator Bridge`（`game-plugin/NavigatorBridge/`）在游戏进程内运行桥接服务，管理器（`modules/navigator/`）作为唯一客户端连接。本文件定义双方的发现方式、传输格式、握手和消息。P1 实现画面推送与状态；P2 消息只预留名称，尚未实现。

## 1. 发现

配套模组启动后监听 `127.0.0.1` 上由系统分配的端口，生成 32 字节随机令牌，写入：

```text
<BepInEx 根目录>/lcmm/navigator-bridge.json
```

由管理器启动的配置中，BepInEx 根目录是 `data/profiles/<配置 ID>/runtime/`，管理器按所选配置读取这个文件。

```json
{ "protocol": 1, "port": 51234, "token": "<64 位小写十六进制>", "pid": 12345 }
```

- 先写临时文件再替换，避免读到半份内容。游戏正常退出时删除；残留文件由下次启动覆盖，管理器连接失败时按「等待游戏」处理。
- 管理器只接受不超过 4 KiB 的普通文件（拒绝链接和重解析点），要求 `port` 非零、`token` 为 64 位十六进制。
- 发现文件不放在 `BepInEx/config/`，以免出现在模组设置编辑和配置分享中。

## 2. 传输

TCP，仅回环地址。每条消息为：

| 字段 | 长度 | 说明 |
| --- | --- | --- |
| 头部长度 | 4 字节，小端 u32 | 1 – 16384 |
| 负载长度 | 4 字节，小端 u32 | 0 – 4194304 |
| 头部 | 头部长度 | UTF-8 JSON 对象，必须含字符串字段 `type` |
| 负载 | 负载长度 | 二进制，只有 `map_frame` 使用 |

长度越界、头部不是 JSON 对象或缺少 `type` 时，接收方直接断开连接。

## 3. 握手

1. 客户端连接后 5 秒内发送 `hello`。
2. 服务端校验令牌（定长比较）和协议版本，成功时回复 `hello_ack`，随后立即发送一条 `status`。
3. 失败时回复 `error` 并断开。

```json
{ "type": "hello", "protocol": 1, "token": "…", "client": "lcmm", "clientVersion": "0.2.3" }
{ "type": "hello_ack", "protocol": 1, "modVersion": "0.1.0", "gameVersion": 73 }
```

`gameVersion` 取游戏的 `GameNetworkManager.gameVersionNum`，菜单尚未初始化时为 `null`。同一时间只服务一个客户端，第二个连接收到 `BUSY`。

## 4. 消息

### 服务端 → 客户端

| `type` | 字段 | 说明 |
| --- | --- | --- |
| `hello_ack` | 见上 | 握手成功 |
| `status` | `phase`、`radarTarget`、`screenMode`、`runInBackground`、`capture` | 约每秒一次，兼作心跳 |
| `map_frame` | `seq`、`width`、`height`、`format`、`capturedAtMs`，负载为图像 | 雷达画面，`format` 固定为 `jpeg` |
| `error` | `code`、可选 `message` | 见第 5 节 |

`status` 字段：

- `phase`：`menu`（未进入飞船场景）、`orbit`（轨道中）、`transit`（降落或起飞中）、`landed`（已着陆）。
- `radarTarget`：雷达当前跟随的目标名，无目标时为 `null`。
- `screenMode`：`exclusive_fullscreen`、`fullscreen_window`、`maximized_window`、`windowed`。为 `exclusive_fullscreen` 时，雷达窗口提示改用无边框或窗口模式。
- `runInBackground`：游戏失去焦点后是否继续运行，正常应为 `true`。
- `capture`：`{ "width", "height", "maxFps" }`，没有雷达画面时为 `null`。

### 客户端 → 服务端

| `type` | 说明 |
| --- | --- |
| `hello` | 握手 |
| `bye` | 主动断开 |

握手后收到其他类型时，服务端回复 `UNSUPPORTED_MESSAGE` 且不执行任何操作，连接保持。

### 预留（P2）

`objects`（终端可访问对象的代码、类型和雷达画面内坐标）、`cmd_switch_target`、`cmd_toggle_code`、`result`。实现前在本文件补充字段并提升协议版本或声明兼容规则。

## 5. 错误码

| 代码 | 时机 |
| --- | --- |
| `TOKEN_REJECTED` | 令牌不符 |
| `PROTOCOL_UNSUPPORTED` | 协议版本不受支持 |
| `BUSY` | 已有客户端连接 |
| `HANDSHAKE_TIMEOUT` | 5 秒内没有收到 `hello` |
| `UNSUPPORTED_MESSAGE` | 握手后收到未知或未实现的消息 |

## 6. 心跳、重连与资源

- 客户端 5 秒内没有收到任何消息即视为断开，按 1、2、4、5 秒退避重新读取发现文件并重连。
- 服务端只在有客户端时强制渲染地图并抓帧。帧率上限默认 20，可在模组配置中设为 1–30；编码未完成时丢弃新帧，不排队。
- 服务端发送队列只保留最新一帧，网络慢时丢弃旧帧。

## 7. 日志与隐私

双方日志不记录令牌、本机完整路径和玩家名。错误日志只写错误类型或错误码。
