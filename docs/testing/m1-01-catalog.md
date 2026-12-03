# M1-01 · Thunderstore 目录与详情验收

## 目录与缓存

- 「浏览模组」首次打开时加载目录。默认按下载量排序，可按关键词和分类筛选，每页最多 20 条。回到「本机管理」后保留目录页面状态。
- 列表、分类和详情分别从 Cyberstorm API 按需读取。详情按《致命公司》社区查询，显示最新版、已选版本、下载体积和作者声明的依赖。依赖栏显示 Thunderstore 原始声明，供后续解析预览使用。
- 支持 Thunderstore 的当前和旧版站点详情链接、带 `/v/<版本>/` 的链接，以及可在《致命公司》社区找到的一般包链接。应用解析受支持的 HTTPS 链接，由固定的 Thunderstore API 地址读取元数据。
- 缓存保留最近写入的 48 项请求，每项上限 512 KiB，常规总上限 24 MiB，有效期 10 分钟。主动更新或缓存过期时请求网络。临时网络错误、限流或响应格式异常时可使用已访问的结果，并显示缓存时间。无结果、无缓存和已访问结果的刷新失败分别显示。
- 列表和详情会在封面接近可见区域时读取 Thunderstore 提供的模组图片。图片缺失、下载失败或无法显示时，使用 Thunderstore 的《致命公司》社区封面。打开目录时在后台获取游戏封面，供离线时重用。首次下载前若无网络，保留底色占位。模组图片和游戏封面分别缓存，每张上限 512 KiB，模组图片缓存最多保留 48 张。
- 当前使用原型的本机数据根。对外发布改用 EXE 同级目录，迁移与免安装体积验收按 M1-05 执行。

接口及筛选参数见 [Thunderstore 路由][routes] 和 [列表实现][listing]。

## 验收记录

- `pnpm check` 通过 19 项离线测试。目录用例验证当前及历史版本链接、拒绝不受支持的地址和封面地址、临时联网失败后的缓存回退、无缓存时报告错误，以及磁盘缓存数量限制。
- `cargo test -p lcmm-catalog --locked live_catalog_smoke -- --ignored` 通过。覆盖分类、MoreCompany 检索、第二页、无结果、当前版详情、历史版 `1.13.0`、版本列表、声明依赖，以及模组图片和游戏封面下载。
- `pnpm tauri build --debug --no-bundle` 通过。Windows 桌面实测打开目录、搜索 MoreCompany、核对最新版 `1.14.0` 与 BepInExPack 依赖，粘贴历史版本链接后选中 `1.13.0`，重复搜索显示缓存时间。断网和限流回退通过离线样本核对。
- Windows 调试版实测 BepInExPack 在目录列表和详情均显示封面。浏览器中的合成样本覆盖正常封面、无封面、下载失败和解码失败，并验证多个占位共用一次游戏封面请求。

[routes]: https://github.com/thunderstore-io/Thunderstore/blob/master/django/thunderstore/api/urls.py
[listing]: https://github.com/thunderstore-io/Thunderstore/blob/master/django/thunderstore/api/cyberstorm/views/package_listing_list.py
