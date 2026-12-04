# Bug 记录

发现问题时，在表格中添加一行即可。Addressed? 填写 `Y` 或 `N`。

| # | 日期 | 时间 | 问题 | Addressed? | Solution |
| --- | --- | --- | --- | --- | --- |
| 1 | 2026-12-04 | 13:15 | Mod download size allowance too small (64MiB) | Y | Changed to 128MiB. |
| 2 | 2026-12-04 | 13:16 | Dependency--The dependency mod's version requirement is too strict (locked onto specific version rather than >=), causes conflict (one requires 1.12, aother one requires 1.10--can't install together) | Y | Ordinary mod dependencies use minimum versions. Compatible installed versions are reused, and the install plan locks one version per package. |
| 3  | 2026-12-04           | 14：08      | Mismatch between dependency reported in Thunderstore preview (when installing a mod) and actual ones listed in manifest.json, The installer treated the preview as complete, so the mismatch triggered "下载包的校验值、清单或目录不符合预期。"                                                                                                                                                                                                        | Y  | Made the manager to fetch the full dependency list.                                                                                                                                               |
| | | | | | |
