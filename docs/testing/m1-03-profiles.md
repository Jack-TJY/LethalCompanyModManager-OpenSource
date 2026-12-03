# M1-03 · 配置与已安装模组

## 操作与影响预览

- 在「本机管理」可以创建配置、复制当前配置和切换目标配置。复制生成独立的配置 ID，保留确切版本、启停状态及配置文件。新配置从自己的加载日志开始。
- 已安装列表显示版本、启停状态和安装来源。停用、启用、卸载和指定版本更新均有确认预览。若共享依赖有使用方，卸载或更新预览会列出直接和传递使用方，并阻止破坏现有版本约束。停用仅检查已启用的使用方。启用前检查所需依赖的版本与状态。
- 「检查更新」查询 Thunderstore 并列出所有高于已装版本的可选项。联网失败时若能读取缓存，界面会标明结果来源。更新锁定用户选定的版本与依赖，展示需下载或复用的包。需要替换其他已锁定版本时，先报告版本冲突。
- BepInExPack 沿用前一步已验证的加载器版本。更新或卸载只处理受管路径，保留原有配置文件及未登记的用户文件。更新沿用原有的启停状态。游戏运行时阻止复制或提交模组改动。

## 数据与命令

配置身份沿用 `profile.json` schema 1。运行清单 schema 3 增加启停状态。schema 1 和 2 的已装模组默认启用，下一次成功提交时写入新格式。停用将受管的插件、补丁和相关资源保存在运行目录的 `.disabled/` 下，配置文件留在原处。

`profile_copy` 和 `profile_change_apply` 沿用任务进度、取消及终态事件。`profile_mods`、`profile_mod_updates`、`profile_change_preview` 分别读取列表、可选版本和变更预览。确认时核对目标配置与原清单的摘要，配置变化后须重新预览。

## 验收记录

- Windows 调试版读取旧配置并显示 MoreCompany `1.14.0` 的版本、启停状态和停用确认。检查更新显示该版本暂无可用更新。
- `pnpm check` 通过 30 项离线测试，包含共享依赖影响、启用前置校验、旧清单默认状态和更新时保留用户配置。Windows 调试版构建通过。
- 联网测试在临时配置安装 MoreCompany `1.13.0`。复制后检查真实版本列表并将副本更新到 `1.14.0`。模拟软件包缓存写入失败，核对原清单、已装版本、启停状态及用户配置均未改变。再次应用成功，核对两个配置保留不同版本。另验证启用、卸载及保留未登记文件。
- Windows 10 Pro x64 22H2，Steam 构建 `22825947`，BepInExPack `5.4.2305`，Doorstop `4.5.0`。两个临时配置分别启用和停用 MoreCompany `1.14.0` 并启动游戏。两次 BepInEx 均启动完成。启用配置记录 1 次插件加载、0 次错误及 MoreCompany 加载证据。停用配置记录 0 次插件加载、0 次错误。

```powershell
pnpm check
pnpm tauri build --debug --no-bundle
cargo test -p lcmm-install --locked live_update_preserves_other_profiles_and_failed_update_retains_config -- --ignored --nocapture
cargo test -p lcmm-install --locked live_steam_switches_enabled_and_disabled_profiles -- --ignored --nocapture
```
