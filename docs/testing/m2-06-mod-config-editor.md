# M2-06 游戏外模组配置编辑

在「模组管理」选中一个配置，点击「模组设置」。选中文件后修改内容并点击「保存设置」。切换文件、重新读取或关闭编辑器时，如果当前文件有未保存的修改，界面会先询问是否放弃草稿。外部程序更新过文件时，编辑器保留草稿，并提示重新读取文件。

编辑器支持所选配置运行目录 `BepInEx/config/` 下直属的 UTF-8 `.cfg` 和 `.json` 文件，单个文件上限 4 MiB。加载器的 `BepInEx.cfg`、子目录和重解析点不在编辑范围内。只读文件可以查看。保存会校验 JSON 语法，保留原有 UTF-8 BOM 和统一的换行格式。编辑混用换行符的文件时，保存会统一使用 LF。

保存与安装共用数据目录锁。后端在暂存前和替换前检查游戏进程、文件内容和只读属性，校验通过后原子替换文件。导出配置时，设置文件仍由用户逐项勾选。

## 验收

2026-12-07，Windows 10 x64 构建 19045，Steam 游戏构建 22825947。

- `pnpm check` 通过，64 项默认测试通过。新增测试覆盖两个配置的同名文件、只读文件、错误的 JSON 和 UTF-8、外部更改、游戏运行保护、重解析点和 Windows 文件占用时替换失败。
- Playwright 使用模拟 IPC 验证设置列表、当前配置、草稿确认、只读状态、外部冲突后重新读取、独立保存及 UTF-8 BOM 和 CRLF 保留。
- `pwsh -NoProfile -File .\build.ps1` 通过并生成 Windows x64 EXE。
- Steam 实机用例通过。用临时数据目录安装 BepInExPack 5.4.2305 和 MoreCompany 1.14.0。保存 `Default Cosmetics = false` 后，游戏到达启动模式选择页，日志确认 MoreCompany 完成加载且跳过默认外观，模组生成的设置文件保留了该值。分享预览列出了设置文件，默认导出省略设置，勾选后导出包含编辑值。

Steam 登录后可运行以下用例。游戏进入启动模式选择页后退出，测试会检查模组的启动日志和设置文件。

```powershell
cargo test -p lcmm-install --locked live_steam_reads_edited_more_company_setting -- --ignored --nocapture
```
