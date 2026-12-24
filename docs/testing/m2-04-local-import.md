# M2-04 手装模组导入

检测到 Steam 游戏目录后，管理器只读扫描 `BepInEx/plugins`、`BepInEx/patchers`、`BepInEx/config`、`BepInEx/core` 和 `BepInEx/Custom Songs`。`core` 中只列出模组附加的依赖库，加载器自带文件由管理器校验的 BepInExPack 提供。打开「导入手装模组」后，可核对相对路径、勾选条目并创建配置。管理器按原路径复制文件。首次导入可能下载固定版本 BepInExPack，已有缓存时可复用。

扫描使用每个目录下的直接子项分组。声明的包版本和依赖用于提示。管理器比对已核对过的 Thunderstore 发布包载荷指纹，命中后显示来源和精确版本，其余文件保留本地身份。此前已导入的配置会在读取时重新核对文件。共享时，精确依赖也能核实时才将识别出的本地模组列入在线重建清单。

导入保留游戏目录的原文件。`BepInEx.cfg`、加载器自带的核心文件、日志和缓存留在原处。`BepInEx` 下其他未受支持的文件和目录也留在原处，并在导入窗口逐项列出。新配置使用管理器校验的加载器及默认设置。本地条目可以查看，单独启停、卸载和在线更新入口仅对由包管理器安装的条目开放。

依赖库和歌曲会复制到新配置，但不写入运行清单。清单内的文件缺失会让配置无法启动，而玩家会自行增删歌曲。分享归档附带依赖库和汉化文件，歌曲可单独勾选，见 [M2-02](m2-02-profile-sharing.md)。

对已有配置，管理页使用当前手装扫描的修订号调用 `profile_repair_preview`。只匹配文件名唯一且内容一致的 GameTranslator 和 CustomBoomboxTracks 插件，安装子目录可不同。展开提示可核对缺少的相对路径，确认后 `profile_repair_apply` 在配置锁内重新比对清单，通过暂存、校验和回滚流程补齐文件。可向已有播放列表添加缺失歌曲，保留同名歌曲、已有设置和原运行清单。游戏运行时禁止修复。此功能扩展了 M2-04 原先只创建新配置的范围。

## 接口与数据

- `profile_local_import_preview` 返回扫描修订号、导入候选、布局或依赖提示以及加载器兼容状态。`leftOut` 列出 `BepInEx` 下不会导入的条目。确认前可重新扫描。
- `profile_local_import_apply` 接收修订号、选定条目和新配置名称，进入现有任务控制。提交前再次验证 Steam 安装和源文件，确认目标完整后发布。
- 含手装条目的运行清单使用 schema 4。新增的 `local_mods` 保留本地文件所有权和可核实的包身份，既有 schema 1–3 仍可读取。后续安装、复制配置和旧原型迁移通过现有事务保留本地条目。

## 验收

2026-12-02，Windows 10 x64 构建 19045，Steam 游戏构建 22825947，BepInExPack 5.4.2305，Doorstop 4.5.0。

- `pnpm check` 通过。离线用合成样本覆盖空目录、声明版本、未知来源、缺失依赖、补丁、设置、路径边界、重复 DLL 和源文件变化。
- 真实 Steam 测试先取消导入并确认没有发布配置，再导入玩家手装的 MoreCompany 1.14.0。模组版启动日志只记录一次插件加载且没有加载错误。
- 创建空配置后启动原版，确认 Steam 启动成功，原目录和新配置的 BepInEx 日志均未追加。源目录内被扫描文件在原版和模组版启动前后的指纹一致。
- 解压最终 ZIP，在图形界面从真实游戏目录导入 61 个项目。确认新配置自动选中，已安装列表显示 MoreCompany 1.14.0 和手装导入状态。该次检查覆盖批量复制，启动隔离由单插件实测覆盖。
- Windows 11 验收按计划挂起。兼容范围见 [M2-04](../PLAN.md#m2-04-手装模组导入)。

### 依赖库与自定义歌曲

2026-12-22，手装目录导入后，GameTranslator 因缺少 `BepInEx/core/XUnity.Common.dll` 启动失败，Custom Boombox Music 找不到 `BepInEx/Custom Songs` 中的歌曲。原因是导入只覆盖插件、补丁和设置三个目录，且窗口没有提示遗漏。现已扩大导入范围并列出遗漏项，比 [M2-04](../PLAN.md#m2-04-手装模组导入) 原定的插件、补丁与关联配置多出依赖库和歌曲。

- 新增离线测试覆盖依赖库与歌曲的扫描和复制、加载器文件优先、遗漏项列表，以及 `core` 与插件目录含相同 DLL 的情况。
- 2026-12-23，Windows 11 上逐项运行 `pnpm check` 所含检查：Rust 格式、Clippy、Vue 类型检查和工作区测试通过。Prettier 忽略 CRLF 检出差异后通过。两项协议关联测试依赖注册表事务，在受限 shell 中报错 6801，在普通终端中通过。
- 同日用临时测试只读扫描真实游戏目录，并把全部 71 个条目复制到临时目录。222 个文件逐字节一致，包含 8 个依赖库和 2 首歌曲，且依赖库和歌曲未写入运行清单。除缓存外，未复制的只有加载器核心文件、`BepInEx.cfg` 和日志。
- 同日把缺少的 8 个依赖库和 2 首歌曲按原路径补入受影响的配置，由管理器启动游戏。玩家确认翻译和歌曲均已恢复，日志不再出现 `XUnity.Common` 加载错误。
- 同日用包含本次修复的 release 构建，在独立数据目录中通过图形界面导入同一游戏目录。窗口列出并默认勾选 71 个条目，依赖库和歌曲带有说明。新配置自动选中，与游戏目录比对 240 个文件逐字节一致，没有缺失。只有 `BepInEx.cfg` 按设计使用管理器默认设置。
- 待完成：启动由新构建导入的配置，确认翻译和歌曲可用。

## 手装包对照

- `doorstop_config.zip` 是一份 BepInEx 安装备份。它含 Doorstop 4.5.0 加载器和配置，以及 75 个插件和补丁文件。75 个文件与游戏目录逐字节一致；游戏目录另外 7 个载荷文件来自下表的三个包。
- 下表三个用户提供的 ZIP 的 SHA-256 均与对应 Thunderstore 下载一致。核对插件 DLL、补丁 DLL、资源包及安装子目录，保留玩家在配置目录里的设置。

| Thunderstore 包 | 版本 | 游戏目录中的安装名 |
| --- | --- | --- |
| [Kaza/GamblingMachineAtTheCompanyFork](https://thunderstore.io/c/lethal-company/p/Kaza/GamblingMachineAtTheCompanyFork/v/1.3.0/) | 1.3.0 | `Kaza-GamblingMachineAtTheCompanyFork` |
| [Evaisa/FixPluginTypesSerialization](https://thunderstore.io/c/lethal-company/p/Evaisa/FixPluginTypesSerialization/v/1.1.4/) | 1.1.4 | `patchers/FixPluginTypesSerialization` |
| [malco/Lategame_Upgrades](https://thunderstore.io/c/lethal-company/p/malco/Lategame_Upgrades/v/3.14.3/) | 3.14.3 | `MoreShipUpgrades` |

同一安装还核实了 MoreCompany 1.14.0、LethalLib 1.2.0、HookGenPatcher 0.0.5、CSync 5.0.1、InputUtils 0.7.14 和 Interactive Terminal API 1.3.3。Lategame Upgrades 声明的 InputUtils 和 Terminal API 精确版本分别为 0.7.7 和 1.3.0，预览会显示未匹配的依赖。游戏目录和用户 ZIP 均只读。

新版免安装包在 Windows 10 打开旧导入配置的副本，已安装列表显示三个指定模组以及 InputUtils 和 Interactive Terminal API 的准确版本。已有运行清单按原字节保留。

Windows 10 上使用旧导入配置的副本，对已识别的 HookGenPatcher 0.0.5 联网检查更新，结果显示在该模组行内。未知来源的条目没有更新入口。检查前后比对配置运行目录内的 233 个文件，SHA-256 一致。
