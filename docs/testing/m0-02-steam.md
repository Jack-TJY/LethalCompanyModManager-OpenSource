# M0-02 · Steam 发现与原版启动验收

## 行为

- 从 Windows Steam 安装位置读取默认库和附加库，验证 App ID `1966720` 的安装清单、游戏程序和 Unity 数据目录。界面显示实际目录和 Steam 构建号。
- 「选择游戏目录」打开系统文件夹对话框。确认时核对所选目录与 Steam 中登记的安装。存在两个有效的 Steam 安装记录时，提示用户先在 Steam 确认有效安装，避免按 App ID 启动到另一份目录。当前目录选择作用于本次运行。
- 「启动原版」重新验证选定目录并向 Steam 发送启动请求。识别到 Doorstop 3 或 4 时，该次启动传入对应的关闭参数。游戏目录存在无法识别的加载文件时，启动入口给出提示。 [Steam 商店页面][game] · [Unity Doorstop 4 参数][doorstop4] · [Unity Doorstop 3 参数][doorstop3]

Steam 定位及 VDF/ACF 解析复用 steamlocate 2.1.1（MIT）。文件夹对话框使用 Tauri Dialog 2.8.4（MIT 或 Apache-2.0）。 [steamlocate][steamlocate] · [Tauri Dialog][dialog]

## 验收记录

- 临时目录样本通过 7 项测试，覆盖无索引的默认库、附加库与中文路径、离线库、缺失游戏文件、未注册副本、损坏或重复清单，以及 Doorstop 参数与未知加载器行为。
- 2026-12-01 在 Windows 10 Pro x64（OS 构建 19045）实测。应用自动发现附加 Steam 库中的游戏，手动选择同一目录后正确显示 Steam 构建 `22825947`。
- 点击「启动原版」后，Steam 从同一目录启动了《致命公司》窗口。实际游戏进程收到 `--doorstop-enabled false`，已装 Doorstop 4.5.0 的加载文件、配置和 BepInEx 日志的指纹与时间戳在前后核对中一致。
- `pnpm check` 与 `pnpm tauri build --debug --no-bundle` 通过。

[game]: https://store.steampowered.com/app/1966720/Lethal_Company/
[doorstop4]: https://github.com/NeighTools/UnityDoorstop#cli-arguments
[doorstop3]: https://github.com/NeighTools/UnityDoorstop/wiki
[steamlocate]: https://github.com/WilliamVenner/steamlocate-rs
[dialog]: https://v2.tauri.app/plugin/dialog/
