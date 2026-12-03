# M0-03 · 模组安装、启动与恢复验收

## 原型范围

管理器可创建多个独立配置。每个配置可预览并安装固定的 MoreCompany `1.14.0` 和 BepInExPack `5.4.2305`。BepInExPack 内部版本为 `5.4.23.5`，携带 Doorstop `4.5.0`。MoreCompany 的清单声明了较早的 `5.4.2100` 前置。本机曾以该声明版本未取得加载证据，最终组合锁定了经过实机验证的 `5.4.2305`。应用从 Thunderstore 下载固定版本，ZIP 指纹用于确认下载与已核对的包一致。 [BepInExPack 5.4.2305][bep] · [MoreCompany 1.14.0][mod]

| 包内位置 | 本地用途 |
| --- | --- |
| `BepInExPack/BepInEx/core/` | 独立运行目录中的加载器和预加载程序集 |
| `BepInExPack/BepInEx/config/BepInEx.cfg` | 该配置自己的 BepInEx 设置 |
| `BepInExPack/winhttp.dll` | 保存在该配置的引导文件中，供干净目录临时部署 |
| `BepInEx/plugins/MoreCompany.dll` | 写入该配置的插件目录 |
| `manifest.json` | 核对包名、版本和作者声明的依赖 |

应用数据位于 `%LOCALAPPDATA%\LethalCompanyModManager\`。`profiles/<id>/profile.json` 存放配置身份。`runtime/lock.json`、BepInEx 运行文件和配置一起从暂存区发布为 `profiles/<id>/runtime/`。下载或解包失败、取消时，已发布配置保持原样。应用界面只显示加载器版本与插件启动的日志标记，完整日志保存在本机配置目录。

工作区通过 reqwest 和 Windows TLS 下载包，通过 zip 解包，并用 sha2 计算指纹。新引入及显式复用的直接依赖按锁定版本核对为 MIT 或 MIT／Apache-2.0 双许可。模组包由应用从源站取得。

## 部署和恢复

- 实机上的 Doorstop `4.5.0` 与固定包中的 `winhttp.dll` 字节一致。模组启动通过 Steam 传入独立配置的预加载程序集路径，并复用该引导文件。手装 BepInEx 文件保留原位。
- 干净游戏目录的预期写入范围是 `winhttp.dll`、`.doorstop_version`、`doorstop_config.ini` 和同盘暂存目录 `.lcmm-bootstrap-<事务 ID>`。先写入本机事务记录，再依次发布默认关闭的配置、版本标记与引导文件，拒绝覆盖同名文件。模组启动显式启用该次加载。
- 游戏运行期间保留写入锁和临时文件。退出或中断后的恢复只移除与记录对应且内容匹配的文件。重开管理器时再次检查，游戏仍运行或 Steam 尚在处理上次启动时延后清理。检测到来源不同的同名引导文件会报告冲突。
- 原版启动使用前一步已验证的 Steam 入口。同一安装中识别到 Doorstop 时，为这次启动传入关闭参数。临时部署恢复前会核对游戏进程状态。

启动方式参考 BepInEx 从 Doorstop 目标程序集定位独立目录的实现，以及 Doorstop 的命令行参数。 [BepInEx 入口][entry] · [Doorstop 4.5.0][doorstop]

## 最小桌面接口

| 命令 | 行为 |
| --- | --- |
| `game_detect(directory?)`、`game_launch(directory, profileId?)` | 查找 Steam 安装。原版启动沿用此前入口，传入配置则返回模组启动任务 ID。 |
| `profile_list`、`profile_create(name)`、`profile_log(profileId)` | 读取和创建本机配置，查看当前配置的加载日志摘要。 |
| `install_preview(profileId)`、`install_apply(profileId, revision)` | 预览固定的软件包与选定配置，通过任务 ID 追踪受版本约束的安装。 |
| `task_cancel(taskId)` | 请求取消。发布配置和已提交的 Steam 启动须完成或恢复后报告结果。 |

进度和终态分别通过 `task:progress` 与 `task:finished` 发送。错误通过稳定错误码返回。在线目录搜索和网页链接解析将在 M1-01 接入。

## 多版本依赖样本

用固定 r2modman 提交的解析器和替代目录数据库复现一组依赖。根包依赖 A 和 B，A 声明 Common `1.0.0`，B 声明 Common `2.0.0`。按同样的 A、B 输入顺序运行，单个模组安装时选中 Common `2.0.0`，已有 Common 时保留现有安装，整合包模式按声明版本查找并保留该样本中先遇到的 Common `1.0.0`。此结果用于设计后续依赖预览与冲突提示。 [r2modman 参考解析器][r2]

## 2026-12-01 验收

- Windows 10 Pro x64，Steam 游戏构建 `22825947`。从桌面界面创建独立配置、下载并校验两包后，Steam 使用该配置的预加载程序集启动游戏。该配置的日志出现 `Loading [MoreCompany 1.14.0]` 和 `Chainloader startup complete`。
- 同一安装切换到原版后，游戏收到禁用 Doorstop 的参数。独立配置的锁定清单和日志、游戏目录中的手装引导文件及 BepInEx 日志经指纹与修改时间核对均一致。
- 离线测试模拟在配置落盘、引导文件发布前中断，验证恢复只移除本次发布的配置和暂存目录，并保留外部引导文件。另验证了归档路径、取消、独立配置的预览和上一阶段的 Steam 发现与启动规则。
- `pnpm check` 通过 14 项离线测试，Windows 调试版构建通过。干净游戏目录的临时部署与恢复使用离线文件样本验证，本机实机验证覆盖复用已有匹配 Doorstop 的路径。

[bep]: https://thunderstore.io/c/lethal-company/p/BepInEx/BepInExPack/v/5.4.2305/
[mod]: https://thunderstore.io/c/lethal-company/p/notnotnotswipez/MoreCompany/v/1.14.0/
[entry]: https://github.com/BepInEx/BepInEx/blob/v5.4.23.5/BepInEx.Preloader/Entrypoint.cs
[doorstop]: https://github.com/NeighTools/UnityDoorstop/tree/v4.5.0
[r2]: https://github.com/ebkr/r2modmanPlus/blob/7b474b61319a5f446feea6ca75fe7c8e176e595f/src/utils/DependencyUtils.ts
