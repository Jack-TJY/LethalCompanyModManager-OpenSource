# M1-02 · 依赖解析与安装事务

## 安装预览

在「本机管理」选定配置，粘贴 Thunderstore 模组链接并查看安装计划。计划显示目标包、传递依赖、锁定版本、依赖来源和待安装包体积。确认后由安装任务下载及解包。

- 普通依赖以作者声明的版本为下限。多个模组依赖同一包时，复用满足所有要求的已装版本；新装或需要升级时，预览选择目录中的最新版本并校验下限。同一包只部署一次，共享清单按最终选定的精确版本还原。检测到依赖缺失、循环或无法满足的下限时，返回对应包和声明来源。
- 为兼容 G1 验证过的启动方式，当前加载器固定为 BepInExPack `5.4.2305` 和 Doorstop `4.5.0`。作者声明 `5.4.2100` 时，安装预览注明对应包及替换版本。其他加载器版本会提示尚未支持。应用启动成功只反映当前运行的日志结果，各模组组合的兼容性仍需实际验证。
- `install_preview(profileId, package?, link?)` 接受包标识或粘贴链接，两项至多提供一项。两项都省略时使用 M0-03 原型计划。`install_apply(profileId, revision)` 仍接收预览返回的修订号。新计划绑定目标配置及预览时的清单；配置变化后须重新预览。

依赖字符串和包布局按 Thunderstore 和 r2modman 的说明核对。 [Thunderstore 包格式][manifest] · [BepInEx 包布局][layout]

## 文件、缓存与恢复

- `cache/packages/` 按包身份、版本和 SHA-256 保存通过校验的 ZIP。每包下载和解包上限均为 500 MiB。下载缓存上限为 256 MiB；超过缓存容量的单个 ZIP 从暂存区安装，成功后释放。下载包超限时会显示单独的提示。启动恢复会清理中断下载遗留的临时文件。复用缓存前重新核对 SHA-256。BepInExPack 与原型 MoreCompany 包还核对既有固定摘要。包清单须与预览的包名、版本和依赖一致，支持 UTF-8 BOM。解包拒绝越界路径、链接、重名和目标文件冲突。
- 常规包文件放入独立运行目录，默认位于包名隔离的 `BepInEx/plugins/` 子目录。按归档布局将 `patchers`、`core`、`monomod` 和 `config` 写到对应位置。安装只写选中的配置。游戏运行期间阻止提交。
- 任务下载和解包时可取消。提交之前构建并校验临时运行目录和新清单，并复制配置里现有的文件。提交时暂存旧运行目录，随后发布新运行目录。发布失败时还原旧目录。重启后检测到中断时，恢复上一个可用目录或清理已提交事务的备份。
- 新运行清单沿用 `runtime/lock.json`，schema 2 保存精确版本、作者声明的依赖、直接安装标记、归档摘要与受管文件。旧 schema 1 仍可读取及启动，原样保留至下一次成功安装。复制旧配置时保留用户文件，旧清单的归属记录仅声明原型已明确管理的文件。

## 验收记录

- Chinese_Localized_Translation `0.1.2` 的前置 GameTranslator `2.4.1` 使用反斜杠记录 ZIP 路径，旧版解包时返回 `PACKAGE_INVALID`。修复后，联网测试 `live_installs_chinese_localized_translation` 在 Windows 临时配置中完成安装，核实简体和繁体翻译文件均写入预期目录。此次验证限于安装，游戏内显示待验证。

- Lategame_Upgrades `3.14.3` 的社区详情显示 6 个依赖，预览数组只包含 4 个。目录在数量不符时读取同一版本的完整依赖。联网测试 `live_installs_lategame_upgrades` 在临时配置中安装了 CSync 和 Interactive_Terminal_API，通过 ZIP 清单校验，并确认 MoreShipUpgrades.dll 已写入。

- 2026-12-04，第 2 项缺陷回归通过。Windows Steam 构建 `22825947` 中，LethalLib `1.2.0` 使用 MonoDetour 和 MonoDetour_BepInEx_5 `0.7.1900`、HookGenPatcher `0.0.5`、BepInExPack `5.4.2305`。BepInEx 记录启动完成，插件加载错误为 0。真实包安装、缓存复用和事务恢复测试通过。

- `pnpm check` 通过 26 项离线测试。新增覆盖传递依赖去重、缺依赖、版本冲突、循环、下载期间取消、坏 ZIP、路径和文件冲突、旧清单读入、发布失败归还旧目录。
- `cargo test -p lcmm-install --locked live_transitive_install_and_recovery -- --ignored --nocapture` 通过。实际安装 LethalLib `1.2.0` → MonoDetour_BepInEx_5 `0.6.3` → MonoDetour `0.6.3`，并验证 HookGenPatcher `0.0.5` 与 BepInExPack `5.4.2305`。在第二个配置重用缓存，无 ZIP 下载事件。模拟旧运行目录移走后中断，恢复后清单一致。随后安装 MoreCompany `1.14.0`，既有依赖与用户配置文件保留。
- `cargo test -p lcmm-install --locked live_steam_launches_transitive_profile -- --ignored --nocapture` 通过。Windows 10 Pro x64 22H2，Steam 游戏构建 `22825947`。游戏进入启动菜单，BepInEx `5.4.23.5` 完成启动，记录 1 次插件加载尝试和 0 次插件加载错误。本次复用已有匹配的 Doorstop `4.5.0`。临时引导文件与外部加载器冲突沿用 M0-03 的离线验证。
- `pnpm tauri build --debug --no-bundle` 通过。Windows 调试版粘贴 LethalLib 的版本链接后可见 5 个包、传递依赖关系、已装加载器标记和版本替换说明。
- `cargo test -p lcmm-install --locked live_installs_and_reuses_large_package -- --ignored` 通过。TooManyEmotes `2.3.17` 的 ZIP 为 124,301,815 字节，解包后为 124,436,868 字节。首次安装正常写入插件，第二个配置复用了下载缓存。Windows 11 x64（系统构建 `26300`）上用 Steam 游戏构建 `22825947` 启动该模组。BepInEx `5.4.23.5` 完成启动，日志确认加载 TooManyEmotes `2.3.17`，插件加载错误为 0。

[manifest]: https://wiki.thunderstore.io/mods/creating-a-package
[layout]: https://github.com/ebkr/r2modmanPlus/wiki/Structuring-your-Thunderstore-package
