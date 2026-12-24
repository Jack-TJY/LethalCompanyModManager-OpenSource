# M2-02 配置清单共享

在模组管理页点击「导出配置」，导出 `.lcmm` 文件。保存对话框按所选配置预填 `LCMM-<配置名>.lcmm`，用户可在保存前改名。接收方将文件拖入管理器，或通过「导入配置」选择文件。导入页面默认填入导出时的配置名，接收方可修改。确认安装后，管理器从 Thunderstore 下载并校验锁定版本，从归档提取本地附件，然后创建新配置。

## 清单接口与兼容

- JSON 清单标识为 `lcmm-profile`，当前 schema 为 1，社区为 `lethal-company`。清单保存加载器版本、包身份和精确版本、SHA-256、启停状态和直接安装标记。配置名称作为可选元数据存于 ZIP 归档注释中，旧版本仍可读取归档中的清单和附件。旧归档或 JSON 缺少该名称时，导入默认名称为「共享配置」。设备路径和游戏存档留在本机。
- `.lcmm` 使用 ZIP 容器，保存 `profile.json`、schema 1 的 `local-mods.json` 和 `local/BepInEx/plugins/` 或 `local/BepInEx/patchers/` 下的附件，保持原相对路径。附件总大小上限为解包后 512 MiB、最多 8192 个文件。
- 配置含模组附加的依赖库或汉化文件时，`local-mods.json` 使用 schema 2，在 `extras` 中列出 `BepInEx/core/` 下加载器和在线包以外的文件，以及 `BepInEx/config/translations/` 和 `BepInEx/config/FontPatcher/` 下的文件。没有这些文件的归档仍写 schema 1，旧版管理器可继续读取。旧版会拒绝 schema 2 归档，导出窗口有提示。
- 导入时，依赖库与加载器或在线包的文件重名则保留后者，汉化文件以归档为准。这些文件不写入运行清单，日后增删不影响配置启动。
- 导出预览的 `leftOut` 列出不支持的文件和目录。`songs` 列出 `BepInEx/Custom Songs/Boombox Music/` 下可勾选的 MP3、OGG、WAV 文件，排除在线包自带的曲目。歌曲默认不选，选中后预选已有的 `boombox.cfg`，可取消。保存命令可接收 `songs` 路径列表，只允许当前配置中的候选文件。
- 含选中歌曲的归档使用 `local-mods.json` schema 3，曲目与其他附件一并计入 `extras` 和容量限制。导入后保留相对路径，歌曲不写入运行清单。归档已有曲目时不混入接收方的本地歌曲。旧版会拒绝 schema 3，未选歌曲时仍使用 schema 1 或 2。
- 已通过发布包指纹核实的手装版本也走下载。若作者声明的依赖版本在原配置中缺失或不同，预览显示差异，仍按原配置的版本重建。常规受管包与旧版 JSON 继续使用严格依赖校验。
- 导入旧版 JSON 时，原有的手装条目名称继续显示为需手动补齐。
- 设置默认不导出。例外是归档含汉化文件时，`preselected` 会预选 `GameTranslator.cfg` 和 `lekakid.lcfontpatcher.cfg`，用户可取消。GameTranslator 默认语言为 `Default` 且不更换字体，缺少该设置时不显示中文。这与 [M2-02](../PLAN.md#m2-02-配置清单共享) 中设置默认不导出的验收有出入，待维护者确认。可勾选 `BepInEx/config` 下的 UTF-8 `.cfg` 和 `.json` 文件。加载器设置 `BepInEx.cfg` 不在范围内。清单上限 512 KiB，单个设置文件上限 32 KiB，选择的设置合计上限 64 KiB。
- 应用壳通过原生拖放或选择器读取分享文件。预览和确认安装使用同一归档快照。导入走现有暂存、包缓存与任务取消流程，新配置原子发布，内部配置与运行清单沿用既有格式。
- r2modman 的共享入口支持 `.r2z` 文件和共享码，Gale 文档说明其共享码与 r2modman 和 Thunderstore Mod Manager 互通。跨管理器格式另行评估。 [r2modman 配置文档](https://github.com/ebkr/r2modmanPlus/wiki/Profiles) · [Gale 共享码说明](https://github.com/Kesomannen/gale/wiki/faq)

## 验收

2026-12-02 至 2026-12-03，Windows 10 x64。两个独立数据目录和两个独立应用目录均使用同一台宿主机。Windows 11 验收按计划挂起，两台物理电脑的重建验收仍待补齐。

- `pnpm check` 通过。离线覆盖锁定版本、非法附件路径、大小写重名、归档遗漏或额外文件、同名冲突以及预览后替换原归档。
- 联网测试在两个独立数据根从 Thunderstore 重建 BepInExPack 5.4.2305 与停用的 MoreCompany 1.14.0，同时还原合成本地附件和选择的设置。旧版 JSON 仍可预览。取消导入后目标列表为空。
- 用桌面版从手装配置导出了 9 个在线模组和 28 个本地条目，共 61 个附件，并通过原生文件选择器导入到新配置。在另一独立数据目录联网重建后，核对 9 个在线包的版本、启停状态及 SHA-256，另有 61 个附件的相对路径和 SHA-256 一致。默认导出包含 0 个设置文件。
- Lategame Upgrades 3.14.3 的 Thunderstore 详情遗漏了发布 ZIP 内声明的 CSync 和 Interactive Terminal API 依赖。对已通过发布包指纹核实的条目，使用发布 ZIP 的完整依赖记录做归档校验。
- 原生拖放入口的单次令牌和多次拖入行为已通过单元测试。宿主机的桌面自动化支持单窗口拖动，资源管理器跨窗口拖放还需人工实测。

### 依赖库与汉化文件

2026-12-23，Windows 11。通过分享文件重建的手装配置缺少 `XUnity.Common.dll` 和汉化文件，GameTranslator 启动失败，游戏内没有中文。

- 新增离线测试覆盖依赖库和汉化文件的导出与导入、重名处理、遗漏项列表、非法路径，以及没有额外文件时保持 schema 1。
- 用真实手装配置的副本导出，再从已有缓存导入到另一个数据目录。9 个在线包和 61 个额外文件重建成功，额外文件逐字节一致，汉化设置随包导入。归档为 238 MB，其中汉化文件约 91 MB。
- 在 release 构建的导出窗口核对了附带文件、遗漏项和预选设置。
- 待完成：启动由新分享文件导入的配置，确认游戏内显示中文。

### 从本机补齐旧分享文件

导入 `.lcmm` 时，若归档里的 `GameTranslator.dll` 或 `CustomBoomboxTracks.dll` 与所选 Steam 游戏目录中唯一同名插件逐字节一致，预览会列出本机可补齐的文件。默认勾选，可取消。这个选项扩展了 M2-02 的导入范围。

- 对没有翻译资源的旧归档，可补齐翻译、字体和配套设置。缺少的 `XUnity.Common.dll` 可单独补齐。音响模组可补齐 NAudio 依赖、`boombox.cfg` 和 `Custom Songs/Boombox Music` 下的 MP3、OGG、WAV 文件。
- `profile_share_import_preview` 可接收游戏目录，返回 `hasTranslator`、`hasBoombox` 和 `localFiles`。确认时 `includeLocal` 缺省为关闭。仅复制预览中的文件到暂存区，复核源路径和内容指纹，跳过已有文件。补齐的文件不写入运行清单。
- 2026-12-23，Windows 11 构建 26300，Steam 游戏构建 22825947，BepInExPack 5.4.2305，GameTranslator 2.4.1，Custom Boombox Music 1.4.0。旧配置启动日志中出现 `XUnity.Common` 加载失败，歌曲目录为空。已补齐 65 个缺失文件，保留原有音响设置。
- 在隔离的临时目录用本机缓存分别重建两份真实归档。schema 1 从游戏目录补齐 66 个文件，schema 2 仅补齐音响设置和两首歌曲。两个配置均通过运行清单校验，66 个文件逐字节匹配。离线测试另覆盖插件内容不同、同名保留、预览后源文件变化及取消。游戏内显示和播放仍待验证。

### 跨配置修复与歌曲选择回归

- 在相同环境下，手装目录新增 5 首 OGG 后，用缓存重建旧归档。修复前先传入缺项的预览列表，确认操作被拒绝。按完整预览修复后，64 个资源、依赖及设置文件和 7 首歌曲逐字节一致，运行清单字节未变，再次预览没有缺项。
- 用修复后的临时副本导出，仅选择一个合成 WAV 测试文件，保留汉化和音响设置。接收端使用独立数据目录和包缓存，不提供游戏目录。重建后 64 个文件与源配置一致，歌曲目录仅有合成样本。个人歌曲未写入分享归档。
- 此轮验证在同一台电脑完成，未验证第二台物理电脑与游戏内效果。工作区默认测试通过 108 项，跳过 16 项。Rust 格式与 Clippy、Vue 类型检查、Prettier（自动识别换行符）、Windows x64 构建通过。

## CurseForge 核对

- 使用 TMCL 的已有凭据对 CurseForge 官方 API 发起只读查询。《致命公司》游戏 ID 为 86318，当时返回 65 个项目。公开目录中也能找到此前通过 Thunderstore 识别的 LethalCompany InputUtils。 [CurseForge API](https://docs.curseforge.com/rest-api/)
- qwbarch 的 Mirage 对应项目 1035898。比对 1.7.0 和 1.7.1 发布包内的 `Mirage.dll`，两个文件的 SHA-256 均与备份里的同名文件不同。备份版本继续随包。 [Mirage 发布文件](https://www.curseforge.com/lethal-company/mods/mirage/files/all)
- OpenBodyCams、TooManyEmotes、CustomBoomboxTracks、GameTranslator、LethalSettings、MaskFixes、MaskedInvisFix、MoreCompanyCosmetics 和 Walkie 未在该 API 目录中找到可核实的对应项目与文件。附带的库和资源按本地附件处理。
