# M2-02 配置清单共享

在模组管理页点击「导出配置」，导出 `.lcmm` 文件。保存对话框按所选配置预填 `LCMM-<配置名>.lcmm`，用户可在保存前改名。接收方将文件拖入管理器，或通过「导入配置」选择文件。导入页面默认填入导出时的配置名，接收方可修改。确认安装后，管理器从 Thunderstore 下载并校验锁定版本，从归档提取本地附件，然后创建新配置。

## 清单接口与兼容

- JSON 清单标识为 `lcmm-profile`，当前 schema 为 1，社区为 `lethal-company`。清单保存加载器版本、包身份和精确版本、SHA-256、启停状态和直接安装标记。配置名称作为可选元数据存于 ZIP 归档注释中，旧版本仍可读取归档中的清单和附件。旧归档或 JSON 缺少该名称时，导入默认名称为「共享配置」。设备路径和游戏存档留在本机。
- `.lcmm` 使用 ZIP 容器，保存 `profile.json`、schema 1 的 `local-mods.json` 和 `local/BepInEx/plugins/` 或 `local/BepInEx/patchers/` 下的附件，保持原相对路径。附件总大小上限为解包后 512 MiB、最多 8192 个文件。
- 已通过发布包指纹核实的手装版本也走下载。若作者声明的依赖版本在原配置中缺失或不同，预览显示差异，仍按原配置的版本重建。常规受管包与旧版 JSON 继续使用严格依赖校验。
- 导入旧版 JSON 时，原有的手装条目名称继续显示为需手动补齐。
- 设置默认不导出。可勾选 `BepInEx/config` 下的 UTF-8 `.cfg` 和 `.json` 文件。加载器设置 `BepInEx.cfg` 不在范围内。清单上限 512 KiB，单个设置文件上限 32 KiB，选择的设置合计上限 64 KiB。
- 应用壳通过原生拖放或选择器读取分享文件。预览和确认安装使用同一归档快照。导入走现有暂存、包缓存与任务取消流程，新配置原子发布，内部配置与运行清单沿用既有格式。
- r2modman 的共享入口支持 `.r2z` 文件和共享码，Gale 文档说明其共享码与 r2modman 和 Thunderstore Mod Manager 互通。跨管理器格式另行评估。 [r2modman 配置文档](https://github.com/ebkr/r2modmanPlus/wiki/Profiles) · [Gale 共享码说明](https://github.com/Kesomannen/gale/wiki/faq)

## 验收

2026-12-02 至 2026-12-03，Windows 10 x64。两个独立数据目录和两个独立应用目录均使用同一台宿主机。Windows 11 验收按计划挂起，两台物理电脑的重建验收仍待补齐。

- `pnpm check` 通过。离线覆盖锁定版本、非法附件路径、大小写重名、归档遗漏或额外文件、同名冲突以及预览后替换原归档。
- 联网测试在两个独立数据根从 Thunderstore 重建 BepInExPack 5.4.2305 与停用的 MoreCompany 1.14.0，同时还原合成本地附件和选择的设置。旧版 JSON 仍可预览。取消导入后目标列表为空。
- 用桌面版从手装配置导出了 9 个在线模组和 28 个本地条目，共 61 个附件，并通过原生文件选择器导入到新配置。在另一独立数据目录联网重建后，核对 9 个在线包的版本、启停状态及 SHA-256，另有 61 个附件的相对路径和 SHA-256 一致。默认导出包含 0 个设置文件。
- Lategame Upgrades 3.14.3 的 Thunderstore 详情遗漏了发布 ZIP 内声明的 CSync 和 Interactive Terminal API 依赖。对已通过发布包指纹核实的条目，使用发布 ZIP 的完整依赖记录做归档校验。
- 原生拖放入口的单次令牌和多次拖入行为已通过单元测试。宿主机的桌面自动化支持单窗口拖动，资源管理器跨窗口拖放还需人工实测。

## CurseForge 核对

- 使用 TMCL 的已有凭据对 CurseForge 官方 API 发起只读查询。《致命公司》游戏 ID 为 86318，当时返回 65 个项目。公开目录中也能找到此前通过 Thunderstore 识别的 LethalCompany InputUtils。 [CurseForge API](https://docs.curseforge.com/rest-api/)
- qwbarch 的 Mirage 对应项目 1035898。比对 1.7.0 和 1.7.1 发布包内的 `Mirage.dll`，两个文件的 SHA-256 均与备份里的同名文件不同。备份版本继续随包。 [Mirage 发布文件](https://www.curseforge.com/lethal-company/mods/mirage/files/all)
- OpenBodyCams、TooManyEmotes、CustomBoomboxTracks、GameTranslator、LethalSettings、MaskFixes、MaskedInvisFix、MoreCompanyCosmetics 和 Walkie 未在该 API 目录中找到可核实的对应项目与文件。附带的库和资源按本地附件处理。
