# M2-09 领航员雷达 · P1 只读画面

在「模组管理」的启动区点击「领航员雷达」，为当前配置打开独立的雷达窗口，可拖到第二台显示器。窗口读取该配置运行目录里的 `BepInEx/lcmm/navigator-bridge.json`，连接配套模组 `LCMM Navigator Bridge` 并显示雷达画面、跟随目标、游戏阶段、帧率和延迟。游戏独占全屏时窗口顶部提示改用无边框或窗口模式。可选「置顶」让窗口保持在其他窗口之上。协议见 [领航员雷达桥接协议](../contracts/navigator-bridge.md)。

点击「领航员雷达」时，管理器先检查所选配置中的配套模组 `BepInEx/plugins/LCMM-NavigatorBridge/LCMM.NavigatorBridge.dll`：

- 已安装且与管理器内置版本相同：直接打开雷达。
- 缺少：询问「添加领航员桥接模组？」。「添加并打开雷达」写入后打开雷达；「不添加」或关闭弹窗时不打开雷达，并提示「缺少游戏内依赖：此配置未安装领航员桥接模组（LCMM.NavigatorBridge.dll），领航员雷达未打开。」
- 版本不同：询问是否更新；「暂不更新」仍用现有版本打开雷达。
- 配置尚未安装 BepInEx：提示先安装任意模组。游戏运行期间写入会被拒绝。

配套模组在构建时嵌入管理器。先运行 `scripts/build-navigator-bridge.ps1`，再构建管理器；没有构建时管理器仍可编译，构建输出警告，检查结果为「未附带」。也可用环境变量 `LCMM_NAVIGATOR_BRIDGE_DLL` 指定 DLL。

```powershell
pwsh -NoProfile -File .\scripts\build-navigator-bridge.ps1 -GameDirectory "<Lethal Company 目录>"
```

没有游戏时，用模拟桥接向某个配置推送合成画面：

```powershell
cargo run -p lcmm-navigator --bin navigator-fake-bridge -- "<data>\profiles\<配置 ID>\runtime" --fps 20 --exclusive --seconds 60
```

`navigator-probe` 不打开窗口，只打印连接状态、状态消息和帧率，可用来检查实机中的配套模组：

```powershell
cargo run -p lcmm-navigator --bin navigator-probe -- "<data>\profiles\<配置 ID>\runtime" --seconds 10
```

## 验收

- 2026-12-19 · `cargo fmt --check`、`cargo clippy --workspace --all-targets -D warnings` 和 `vue-tsc` 通过。`lcmm-navigator` 15 项测试通过，覆盖帧格式上限、截断与非法头部、发现文件的大小与类型和令牌格式、握手成功、令牌错误、协议不符、`BUSY`、游戏未启动时等待、断线后重连、残留发现文件和 1 秒内停止。`src-tauri` 新增编码用例通过。
- 同日 `cargo test --workspace` 中 `protocol::association` 的两项注册表测试在本机失败（Windows 错误 6801，注册表事务服务不可用），与本步骤无关，其余全部通过。本机 Git 以 CRLF 检出，`prettier --check` 报告行尾差异；加 `--end-of-line auto` 后全部通过。本机 `node_modules` 与锁文件不一致，`pnpm` 要求重装，以上前端检查直接调用已安装的工具。
- 配套模组在 .NET SDK 下以 `netstandard2.1` 构建，0 警告，引用本机游戏（Unity 2022.3.62f2）与 BepInEx 5 程序集。所用游戏成员已对照本机 `Assembly-CSharp.dll` 元数据核实：`ManualCameraRenderer.MeetsCameraEnabledConditions(PlayerControllerB)`、`mapCamera`、`LostSignalUI`、`playerIsInCaves`、`radarTargets`、`targetTransformIndex`，`StartOfRound.mapScreen`、`inShipPhase`、`shipHasLanded`，`GameNetworkManager.gameVersionNum`。
- 互通：把配套模组的 `BridgeServer.cs` 与 `Protocol.cs` 编入控制台程序，以 Rust `navigator-probe` 连接，验证握手、每秒状态、约 16 帧/秒的画面（受测试程序节拍限制）、第二个客户端收到 `BUSY`、篡改令牌后收到 `TOKEN_REJECTED`，以及退出时删除自己写入的发现文件。
- 桌面应用（调试版、Windows 11 Pro 26300、单显示器）：新建临时配置后打开雷达窗口，未启动模拟桥接时显示「等待游戏」；启动后显示已连接、已着陆、跟随目标、19–20 帧/秒、延迟约 2 ms 和独占全屏提示。把前台切到管理器主窗口后，雷达在 7 秒内持续更新，帧率保持 20。模拟桥接退出后发现文件被删除，窗口回到「等待游戏」并淡化最后一帧。雷达窗口的 WebView2 进程使用独立数据目录 `webview-radar`，命令行带 `--disable-background-timer-throttling`、`--disable-renderer-backgrounding` 和 `--disable-backgrounding-occluded-windows`。

- 2026-12-19 · 配套模组自动添加：`lcmm-install` 新增 3 项测试，覆盖没有加载器的配置、未附带模组的构建、缺少→安装→相同→版本不同→更新，以及目标位置被目录或文件占用时报告冲突。发布版在测试数据的副本上实测：点击按钮出现弹窗；「不添加」关闭弹窗，雷达未打开并显示缺少依赖提示；「添加并打开雷达」写入与构建产物逐字节相同的 DLL 并打开雷达；再次点击直接打开雷达。

- 2026-12-19 · 收到第一帧（以及画面尺寸变化）时，雷达窗口按画面宽高比调整高度，使画面占满窗口而不留左右黑边，高度超过屏幕时改为缩小宽度。之后可自由调整窗口大小。用模拟桥接实测：窗口从 736×799 调整为 736×811，画面占满宽度。

## 未验证

- 未在真实游戏中运行配套模组：地图摄像机强制渲染、GPU 回读与 JPEG 编码、画面方向（可在配置中开启 `FlipVertical`）、颜色是否与飞船屏幕一致、游戏失焦后继续运行，以及对帧率的影响。
- 未在双显示器、雷达窗口被完全遮挡或最小化、游戏独占全屏的真实组合下测试。
- 房主与加入者两种身份、10 分钟连续运行和反复切换焦点的长时间测试留给 P4。
