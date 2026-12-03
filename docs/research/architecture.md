# M0-01 · 技术选型与 Windows 工作区

## 决定

采用独立实现，桌面壳用 Tauri 2，业务层用 Rust，界面用 Vue 3、TypeScript 和 Vite。仓库名沿用 `LethalCompanyModManager`，窗口标题为「致命公司模组管理器」，应用标识为 `io.github.jack-tjy.lethal-company-mod-manager`。首版面向 Windows x64 的 Steam 版游戏。

| 方案 | 可利用的部分 | 开发与维护成本 |
| --- | --- | --- |
| 派生 r2modman | 可保留完整的 Thunderstore 浏览、配置、依赖处理与启动流程，最快获得可用的基础功能。 | 要保留 Electron、Quasar、上游多游戏配置和相应构建流程。长期派生需要跟进上游更新，维护 Windows 专用改动和数据兼容。 |
| 抽取 r2modman 的安装与启动 | BepInEx 包部署、Doorstop 版本分支和 Windows 启动逻辑有现成实现可核对。 | 安装器接收上游配置和包模型，并依赖文件服务。启动侧还接入游戏状态、日志和进程服务。抽取后仍需维护适配层，TypeScript 逻辑也无法直接作为 Rust 模块复用。 |
| 独立实现（选中） | 可按单游戏验证 Steam、BepInEx、配置隔离和恢复，沿用 TMCL 熟悉的桌面技术栈。 | 需要自己验证包布局、依赖行为、启动和文件恢复。优先用 M0-02、M0-03 尽早验证这些行为。 |

r2modman 核对基准为 `7b474b6`。BepInEx 安装涉及配置目录和文件服务，游戏启动指令区分 Doorstop v3 与 v4，部署侧跟踪游戏目录里的关联文件。M0 用这些行为做实测对照。 [上游构建说明][r2-build] · [BepInEx 安装器][r2-bepinex] · [启动指令][r2-launch] · [文件部署][r2-linker]

## 许可与署名

- r2modman 源码采用 MIT。日后引入其中的代码时，应记录所用版本和文件，并保留上游版权和许可声明。当前工作区只引用上游行为和文档，代码与应用图标均在本项目创建。 [r2modman 许可证][r2-license]
- Tauri 与其 JS API、CLI 可按 MIT 或 Apache-2.0 使用。Vue、Vite 和 Vue 插件为 MIT，TypeScript 为 Apache-2.0。直接依赖版本由 `Cargo.lock` 与 `pnpm-lock.yaml` 锁定。对外分发时，以实际构建产物为准核对并随附所需的第三方声明。 [Tauri 源码与许可][tauri] · [Vue][vue] · [Vite][vite] · [TypeScript][typescript]
- 本项目当前为私有开发。若维护者决定开源，建议使用 MIT，届时添加项目许可证。BepInEx 和模组作为用户选择的下载内容，保持原作者的来源与版本信息，分发范围按各自许可确认。 [BepInExPack][bepinex]

## 代码与数据边界

- M0-01 的 Rust 工作区只有 `src-tauri/`。前端在 `ui/`，只读桌面应用版本，因而能验证 WebView 与原生应用之间的 IPC。Steam、包源和安装业务随对应步骤接入。
- M0-02 在 `core/steam/` 放 Steam 库发现、路径校验和启动。M0-03 开始在 `modules/install/` 放包布局、BepInEx 部署和恢复，Rust 业务层独立于 Tauri。Tauri 命令负责宿主交互和 IPC。
- 本工具使用自己的配置与缓存目录。配置清单按 schema 版本迁移，缓存允许重新下载，部署记录保存归属和恢复所需的信息。r2modman 或 Gale 的数据以后经 M2-02 评估，从显式导入入口读取并复制到新配置，保留原目录。M0-03 实测后再固化游戏目录写入规则。

## Windows 本地构建

需要 Node.js 22.13 或更新版本、pnpm 11.15.0、Rust stable 的 Windows MSVC 工具链、Visual Studio 的 C++ 桌面开发工具，以及 Microsoft Edge WebView2 Runtime。 [Tauri 的 Windows 前置工具][tauri-prereq]

在仓库根目录运行以下命令。

```powershell
pnpm install --frozen-lockfile
pnpm check
pnpm tauri dev
```

`pnpm check` 运行前端格式与类型检查、Rust 格式检查、Clippy 和 Cargo 测试。Vite 开发服务使用 `127.0.0.1:1420`。用 `pnpm tauri build --debug --no-bundle` 构建供实机运行的 `target/debug/lethal-company-mod-manager.exe`，窗口应显示从 Tauri 读取的应用版本。

本机用 Node.js 24.18.0、pnpm 11.15.0、Rust 1.97.1（Windows x64 MSVC）验证了锁定安装、项目检查、开发启动和独立调试构建。通过 Windows 辅助功能接口确认两个启动入口均渲染出「桌面版本 0.1.0」，前端到桌面端的版本读取成功。当前 Cargo 测试入口尚无业务测试用例。

下一步 M0-02 处理 Steam 库发现与原版启动。游戏目录写入、模组部署和联机都留待对应步骤的实机验收。

[r2-build]: https://github.com/ebkr/r2modmanPlus/blob/7b474b61319a5f446feea6ca75fe7c8e176e595f/BUILDING.md
[r2-license]: https://github.com/ebkr/r2modmanPlus/blob/7b474b61319a5f446feea6ca75fe7c8e176e595f/LICENSE
[r2-bepinex]: https://github.com/ebkr/r2modmanPlus/blob/7b474b61319a5f446feea6ca75fe7c8e176e595f/src/installers/BepInExInstaller.ts
[r2-launch]: https://github.com/ebkr/r2modmanPlus/blob/7b474b61319a5f446feea6ca75fe7c8e176e595f/src/r2mm/launching/instructions/instructions/loader/BepInExGameInstructions.ts
[r2-linker]: https://github.com/ebkr/r2modmanPlus/blob/7b474b61319a5f446feea6ca75fe7c8e176e595f/src/r2mm/manager/ModLinker.ts
[tauri]: https://github.com/tauri-apps/tauri
[tauri-prereq]: https://v2.tauri.app/start/prerequisites/#windows
[vue]: https://github.com/vuejs/core
[vite]: https://github.com/vitejs/vite
[typescript]: https://github.com/microsoft/TypeScript
[bepinex]: https://thunderstore.io/c/lethal-company/p/BepInEx/BepInExPack/
