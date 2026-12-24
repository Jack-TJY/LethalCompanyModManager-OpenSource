# 《致命公司》模组管理器

面向 Windows x64 和 Steam 版《致命公司》的轻量免安装模组管理器。可以浏览 Thunderstore、管理多套模组配置，并从同一个界面启动原版或模组版游戏。

![模组管理界面示例](docs/testing/m1-04-home-windows.jpg)

## 主要功能

- 在应用内**搜索和安装** Thunderstore 模组、查看封面和版本，也可以粘贴模组链接。确认安装前可查看依赖。
- 创建、复制和删除配置，各配置可保留不同的模组组合及版本。
- **导入手装模组**时，扫描已有的 BepInEx 手装模组并复制到新配置。已核实来源和版本的条目支持检查更新。
- 导出 `.lcmm` 文件，接收方拖入后确认创建新配置。能识别的模组按锁定版本下载，未识别的本地模组随包还原。也可打开旧版 JSON 清单。
- **分享汉化和自定义音响**时，保留预选的汉化设置，逐首勾选有权分享的歌曲。双方都要使用支持歌曲附件的新版管理器。旧配置若缺少这些文件，且 Steam 游戏目录中有相同的手装插件，可在「模组管理」展开提示并选择「补齐缺失文件」。本机没有原文件时，请分享者从完整配置重新导出。

## 使用方式

1. 将构建好的 ZIP 解压到可写目录，双击 `lethal-company-mod-manager.exe`。应用使用系统的 Microsoft Edge WebView2 Runtime。
2. 管理器会检测 Steam 游戏目录，也可以在「游戏设置」里手动选择。
3. 创建或导入一套配置，安装所需模组，再从管理页启动游戏。便携数据存放在 EXE 同级的 `data/` 目录。

详细操作见 [便携版使用说明](docs/portable/README.txt)。

## 从源码构建

需要 Windows x64、Node.js 22.13 或更新版本、pnpm 11.15.0、Rust stable（MSVC）、Visual Studio C++ 桌面开发工具和 WebView2 Runtime。便携打包还需要 PowerShell 7.3+ 与 `cargo-about`。

在仓库根目录运行以下脚本可安装前端依赖并构建 Windows x64 发布版 EXE。脚本需要 PowerShell 7.3+，完成后会显示生成文件的位置。

```powershell
pwsh -NoProfile -File .\build.ps1
```

开发时可运行以下命令安装依赖、检查代码并启动开发版。

```powershell
pnpm install --frozen-lockfile
pnpm check
pnpm tauri dev
```

退出开发版后，运行打包脚本生成 Windows x64 便携 ZIP。

```powershell
pwsh -NoProfile -File scripts/build-portable.ps1
```

ZIP 生成在 `target/portable/`。更多构建细节见 [Windows 便携打包](docs/testing/m1-05-portable.md)。

## 许可证

项目自有代码采用 [MIT](LICENSE)。第三方依赖适用各自的许可证，便携包会附带相应许可与声明。游戏和模组文件由各自渠道提供。
