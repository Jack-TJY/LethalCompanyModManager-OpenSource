import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";

export interface SteamGame {
  directory: string;
  buildId: string | null;
  vanillaStatus: "ready" | "doorstop3" | "doorstop4" | "unsupportedLoader";
}

const messages = {
  STEAM_NOT_FOUND: "未找到 Steam 客户端。请安装 Steam 后重新检测。",
  STEAM_LIBRARY_UNREADABLE:
    "无法读取 Steam 库信息。请在 Steam 中检查安装位置和库状态。",
  GAME_NOT_FOUND: "Steam 库中未找到完整的《致命公司》。请确认游戏已安装。",
  INVALID_GAME_DIRECTORY:
    "所选目录中缺少游戏程序或 Lethal Company_Data 文件夹。",
  GAME_NOT_IN_STEAM_LIBRARY:
    "请在 Steam 中查看《致命公司》的本地文件，并选择 Steam 记录的安装目录。",
  MULTIPLE_STEAM_INSTALLATIONS:
    "多个 Steam 库都记录了《致命公司》。请在 Steam 中确认有效安装，再重新检测。",
  UNSUPPORTED_LOADER:
    "无法临时关闭识别到的加载器。请先处理该加载器，再重新检测。",
  STEAM_LAUNCH_FAILED: "无法启动 Steam。请打开 Steam 后重试。",
  OPERATION_BUSY: "已有操作正在运行，请等它结束。",
  DATA_UNAVAILABLE: "无法读写管理器数据目录，请检查权限和磁盘空间。",
  INVALID_PROFILE_NAME: "请输入 1–48 个字符的配置名称。",
  PROFILE_NOT_FOUND: "找不到该配置，请刷新。",
  PROFILE_ALREADY_EXISTS: "此复制目标已存在，请重新复制。",
  LEGACY_RECOVERY_PENDING:
    "旧版管理器有未完成的操作。请先用旧版打开并完成恢复，再关闭旧版重试。",
  LOCAL_IMPORT_CHANGED: "游戏目录中的文件已变化，请重新扫描并确认。",
  LOCAL_IMPORT_UNSAFE: "导入选择或文件路径无效，请重新扫描。",
  SHARE_INVALID:
    "分享文件的格式或内容无效。请使用管理器导出的 .lcmm 文件或旧版 JSON 清单。",
  SHARE_TOO_LARGE: "分享文件超过大小或条目数量上限。",
  SHARE_INTEGRITY_MISMATCH: "下载包校验值与清单不一致，配置未创建。",
  LIBRARY_PACKAGE_IN_USE: "该模组包仍被配置引用，无法移除。",
  LIBRARY_PACKAGE_NOT_FOUND: "找不到这个共享模组包，请刷新模组库。",
  PROFILE_INCOMPLETE: "此配置缺少安装文件，无法启动。",
  MOD_SETTING_UNAVAILABLE: "此设置文件已移除，或无法在当前配置中安全打开。",
  MOD_SETTING_READ_ONLY: "设置文件为只读，无法保存。",
  MOD_SETTING_INVALID_TEXT: "设置文件须为 UTF-8 文本，并且不能包含空字符。",
  MOD_SETTING_INVALID_JSON: "JSON 语法有误，请修正后保存。",
  MOD_SETTING_CHANGED:
    "磁盘上的文件已被修改。请复制需要保留的草稿内容，再重新读取文件。",
  MOD_SETTING_TOO_LARGE: "设置文件超过 4 MiB，无法在这里编辑。",
  MOD_SETTING_INVALID_VALUE: "请检查设置值的类型和取值范围。",
  MOD_SETTING_PRESET_INVALID: "模组设置预设无效，或选中的设置无法导出。",
  MOD_SETTING_PRESET_MISMATCH: "预设须匹配当前模组、安装版本和设置文件。",
  INSTALL_PLAN_CHANGED: "安装计划已变化，请刷新后再安装。",
  DEPENDENCY_MISSING: "Thunderstore 上找不到所需依赖或该版本已下架。",
  DEPENDENCY_CONFLICT: "依赖要求不同的版本，无法在同一配置中安装。",
  DEPENDENCY_CYCLE: "依赖存在循环，无法生成安装顺序。",
  DEPENDENCY_LIMIT: "依赖规模超出安装器支持的范围。",
  DEPENDENCY_DISABLED: "所需依赖已停用，请先在当前配置中启用它。",
  PACKAGE_NOT_INSTALLED: "当前配置中找不到该模组，请刷新列表。",
  PACKAGE_CHANGE_BLOCKED: "依赖关系阻止了这次改动，请重新查看影响范围。",
  PACKAGE_UPDATE_INVALID: "请选择比已安装版本更新的版本。",
  PACKAGE_LOADER_UNSUPPORTED: "该模组要求当前安装器尚未验证的加载器版本。",
  PACKAGE_FILE_CONFLICT: "软件包的目标文件与配置中的现有文件冲突。",
  INSTALL_RECOVERY_PENDING: "配置安装中断，当前无法完成自动恢复。",
  PACKAGE_DOWNLOAD_FAILED: "无法从 Thunderstore 下载，请检查网络后重试。",
  PACKAGE_DOWNLOAD_TOO_LARGE: "模组压缩包超过管理器的下载大小上限。",
  PACKAGE_INVALID: "下载包的校验值、清单或目录不符合预期。",
  CANCELLED: "操作已取消。",
  GAME_ALREADY_RUNNING: "《致命公司》正在运行，请先退出游戏。",
  NAVIGATOR_BRIDGE_UNAVAILABLE:
    "此版本的管理器没有附带领航员桥接模组，无法自动安装。",
  GAME_UNAVAILABLE: "无法验证 Steam 游戏或进程状态，请重新检测。",
  LAUNCH_FAILED: "Steam 模组版启动请求失败。",
  LAUNCH_TIMED_OUT: "等待 Steam 启动游戏超时，请检查 Steam 状态。",
  MOD_NOT_LOADED: "本次运行的日志未确认加载器完成启动，或记录了插件加载错误。",
  BOOTSTRAP_CONFLICT:
    "检测到现有 Doorstop 文件或写入冲突。请检查游戏目录后重试。",
  RECOVERY_PENDING: "Steam 仍可能在处理上次启动请求，请稍后重试。",
  RECOVERY_CONFLICT:
    "上次部署的文件已变化或无法清理。请核对 winhttp.dll 与 doorstop_config.ini 的归属。",
  OPERATION_FAILED: "操作未完成，请重试。",
  CATALOG_INVALID_LINK: "请粘贴 Thunderstore 上《致命公司》的模组链接。",
  CATALOG_INVALID_QUERY: "模组查询请求无效。",
  CATALOG_NOT_FOUND: "Thunderstore 上找不到这个模组或指定版本。",
  CATALOG_UNAVAILABLE: "暂时无法连接 Thunderstore，请检查网络。",
  CATALOG_BUSY: "Thunderstore 请求过多，请稍后重试。",
  CATALOG_INVALID_RESPONSE: "Thunderstore 返回的数据无法读取。",
};

export function steamErrorMessage(error: unknown): string {
  if (typeof error === "object" && error !== null && "code" in error) {
    const code = error.code;
    if (typeof code === "string" && Object.hasOwn(messages, code)) {
      const message = messages[code as keyof typeof messages];
      const packageName =
        "package" in error && typeof error.package === "string"
          ? ` 所需包 ${error.package}。`
          : "";
      const requiredBy =
        "requiredBy" in error && typeof error.requiredBy === "string"
          ? ` 由 ${error.requiredBy} 声明。`
          : "";
      const selectedVersion =
        "selectedVersion" in error && typeof error.selectedVersion === "string"
          ? ` 当前选定版本为 ${error.selectedVersion}。`
          : "";
      return message + packageName + requiredBy + selectedVersion;
    }
  }
  return messages.OPERATION_FAILED;
}

export function detectSteamGame(directory: string | null) {
  return invoke<SteamGame>("game_detect", { directory });
}

export function launchVanilla(directory: string) {
  return invoke<null>("game_launch", { directory, profileId: null });
}

export function chooseGameDirectory(defaultPath?: string) {
  return open({
    title: "选择《致命公司》安装目录",
    directory: true,
    multiple: false,
    defaultPath,
  });
}
