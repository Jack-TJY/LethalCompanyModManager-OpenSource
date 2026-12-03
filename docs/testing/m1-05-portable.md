# M1-05 Windows 免安装内测包

## 构建和使用

在 Windows x64 上准备 [项目构建工具](../research/architecture.md)和 `cargo-about 0.9.2`。依赖解析使用锁文件。打包时读取第三方许可证，并核对微软 WebView2 SDK 中的静态加载器与链接版本是否一致。

```powershell
pnpm install --frozen-lockfile
cargo install cargo-about --version 0.9.2 --locked
pwsh -NoProfile -File scripts/build-portable.ps1
```

生成文件位于 `target/portable/LCMM-0.1.0-windows-x64.zip`。包内有 EXE、[使用说明](../portable/README.txt)、第三方许可证和所需的 MPL 源码归档。客户端通过系统 WebView2 运行。项目的公开许可证由维护者确认。

`data/` 由 EXE 所在目录确定，包括 `profiles/`、`cache/`、`staging/`、`webview/` 和保存手选 Steam 目录的 `settings.json`。已保存的游戏路径在启动时重新验证，失效时回到 Steam 自动检测。更换目录前退出游戏并关闭管理器。

在「游戏设置」中手动确认后，管理器从原型数据根读取配置和运行目录。旧数据仍可供旧版使用。迁移保留配置 ID、精确版本和模组设置，已有同 ID 的配置优先保留。旧缓存、游戏日志、暂存文件和部署记录留在旧目录。存在未完成事务时，先用旧版完成恢复。若迁移中断，再次运行会继续处理尚未迁移的配置。

## 验收记录

2026-12-02，Windows 10 x64 构建 19045，WebView2 158.0.4370.45。Steam 客户端与游戏库位于不同磁盘，游戏构建 22825947。

| 检查 | 结果 |
| --- | --- |
| 归档及体积 | 4,582,221 字节（4.37 MiB），EXE 为 13,427,200 字节。解压后的 EXE 与发布构建哈希一致。 |
| 解压启动 | 中文和空格路径，启动工作目录与 EXE 目录不同。应用显示主界面并识别另一磁盘上的 Steam 游戏。WebView2 数据写入 EXE 同级的 `data/webview/`。 |
| 参考冷启动 | 463 ms。从新解压目录创建进程到 Windows 主窗口进入输入空闲状态。该次测量包含新建应用数据，使用已启动的宿主机。 |
| 目录缓存 | 首次打开 Thunderstore 浏览，`data/cache/catalog/` 为 176,038 字节（8 个文件）。 |
| 显式迁移 | 从原型目录迁入 MoreCompany 1.14.0 和 BepInExPack 5.4.2305。检查原配置文件和运行清单哈希、已安装列表和游戏日志隔离。默认测试覆盖重试、同 ID 保留、取消、占用锁和旧事务阻止迁移。 |
| 移动与替换 EXE | 手选另一磁盘上的 Steam 游戏目录。退出后移动整个目录，再用同一构建的 EXE 覆盖。重开后配置和 Steam 路径保留，配置文件和运行清单哈希一致。 |
| Steam 启动与已有加载器 | 使用迁移来的配置启动模组版，日志确认加载 MoreCompany。游戏运行时配置下拉禁用。原版以禁用 Doorstop 的参数启动，已有 Doorstop 4.5.0 文件的哈希在启动切换后保持一致。 |
| 启动失败提示 | 用同名文件占用 `data`，看到原生写入失败提示，原文件保留。为测试进程指定不存在的 WebView2 固定版本目录，看到缺运行库提示和微软官方下载入口。 |
| 本地与联网检查 | `pnpm check` 通过，默认测试 33 项。Thunderstore 真实依赖安装、事务恢复及更新失败后保留可用配置的独立测试通过。 |

### 待验收

- Windows 11 验收暂挂。H 盘通用虚拟机 `Win11-General` 已重置系统并进入初始账户设置。恢复验收后补测标准用户解压启动、系统明暗切换、透明关闭后的实色背景、Snap Layouts、150% 缩放与高对比度。
- 未知或不兼容的手装加载器已有单元测试覆盖。发布包实机的冲突提示和完整 G2 流程仍需按 [计划](../PLAN.md#m1-05-windows-免安装内测包)核对。
