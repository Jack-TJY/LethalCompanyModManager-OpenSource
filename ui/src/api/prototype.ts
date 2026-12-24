import { invoke } from "@tauri-apps/api/core";
import type { PackageRef } from "./catalog";

export interface Profile {
  id: string;
  name: string;
  installed: boolean;
}

export interface SharedLibraryEntry {
  id: string;
  source: "thunderstore";
  namespace: string;
  name: string;
  version: string;
  sha256: string;
  bytes: number;
  profiles: { id: string; name: string }[];
}

export interface SharedLibrary {
  entries: SharedLibraryEntry[];
  unknownArchives: number;
  unknownBytes: number;
  canRemove: boolean;
}

export interface InstallPlan {
  profileId: string;
  revision: string;
  installed: boolean;
  downloadBytes?: number;
  loaderSubstitutions?: string[];
  packages: {
    namespace: string;
    name: string;
    version: string;
    installed?: boolean;
    enabled?: boolean;
    requiredBy?: string[];
  }[];
}

export interface ProfileLog {
  moreCompanyLoaded: boolean;
  chainloaderStarted: boolean;
  pluginLoadAttempts: number;
  pluginLoadErrors: number;
  lines: string[];
}

export interface ModSetting {
  text: string;
  revision: string;
  readOnly: boolean;
}

export type ChangeKind = "enable" | "disable" | "remove" | "update";

export interface InstalledMod {
  namespace: string;
  name: string;
  version: string;
  enabled: boolean;
  direct: boolean;
  loader: boolean;
  local: boolean;
  localPath: string | null;
}

export interface SettingKey {
  section: string;
  key: string;
}

export interface SettingEdit extends SettingKey {
  value: string;
}

export interface SettingField extends SettingEdit {
  kind: "boolean" | "integer" | "number" | "text" | "choice";
  typeName: string;
  description: string;
  defaultValue: string | null;
  min: string | null;
  max: string | null;
  choices: string[];
}

export interface FormFile {
  name: string;
  revision: string;
  readOnly: boolean;
  fields: SettingField[];
}

export interface ModSettingsForm {
  files: FormFile[];
  unsupported: string[];
  mayGenerate: boolean;
  canExchange: boolean;
}

export interface PresetDiff extends SettingEdit {
  current: string | null;
  issue: "missing" | "typeChanged" | "invalidValue" | "unchanged" | null;
}

interface SettingFormTarget {
  item: InstalledMod;
  file: string;
  revision: string;
}

export type SettingAvailability = "editable" | "mayGenerate";

export interface LocalImportPlan {
  revision: string;
  unsupportedLoader: boolean;
  issues: string[];
  leftOut: string[];
  items: {
    path: string;
    name: string;
    files: string[];
    verified: { namespace: string; name: string; version: string } | null;
    declared: {
      name: string;
      versionNumber: string;
      dependencies: string[];
    } | null;
    unresolvedDependencies: string[];
    duplicateBinary: boolean;
  }[];
}

export interface ShareManifest {
  loader: string | null;
  packages: {
    namespace: string;
    name: string;
    version: string;
    enabled: boolean;
    direct: boolean;
  }[];
  manualMods?: string[];
  settings?: { name: string }[];
}

export interface ShareImportPlan {
  revision: string;
  suggestedName: string | null;
  manifest: ShareManifest;
  downloadBytes: number;
  bundled: string[];
  dependencyWarnings: string[];
  extras: string[];
  hasTranslator: boolean;
  hasBoombox: boolean;
  localFiles: string[];
}

export interface UpdateOptions {
  installedVersion: string;
  versions: string[];
  stale: boolean;
}

export interface ChangePlan {
  profileId: string;
  revision: string;
  kind: ChangeKind;
  target: Pick<InstalledMod, "namespace" | "name" | "version">;
  nextVersion: string | null;
  affected: string[];
  blockers: string[];
  install: InstallPlan | null;
}

export const stages = {
  downloading: "下载软件包",
  extracting: "解包到暂存目录",
  copying: "复制配置文件",
  publishing: "写入配置",
  preparing: "准备加载器",
  starting: "等待 Steam 启动游戏",
  running: "游戏正在运行",
  cleaning: "检查部署文件",
};

export interface TaskProgress {
  taskId: string;
  stage: keyof typeof stages;
  bytesDone: number;
  bytesTotal: number | null;
  cancellable: boolean;
}

export interface TaskFinished {
  taskId: string;
  state: "succeeded" | "failed" | "cancelled";
  error: { code: string } | null;
}

export const listProfiles = () => invoke<Profile[]>("profile_list");
export const listSharedLibrary = () =>
  invoke<SharedLibrary>("shared_library_list");
export const removeSharedPackage = (id: string) =>
  invoke<void>("shared_library_remove", { id });
export const previewShareExport = (profileId: string) =>
  invoke<{
    manifest: ShareManifest;
    settings: string[];
    bundled: string[];
    dependencyWarnings: string[];
    extras: string[];
    preselected: string[];
    songs: string[];
    hasTranslator: boolean;
    hasBoombox: boolean;
    leftOut: string[];
  }>("profile_share_export_preview", { profileId });
export const saveShare = (
  profileId: string,
  settings: string[],
  songs: string[],
) =>
  invoke<boolean>("profile_share_export_save", { profileId, settings, songs });
export const openShare = (dropped?: string, directory?: string) =>
  invoke<ShareImportPlan | null>("profile_share_import_preview", {
    dropped,
    directory,
  });
export const applyShare = (
  revision: string,
  profileId: string,
  name: string,
  includeLocal: boolean,
) =>
  invoke<string>("profile_share_import_apply", {
    revision,
    profileId,
    name,
    includeLocal,
  });
export const deleteProfile = (profileId: string) =>
  invoke<string>("profile_delete", { profileId });
export const scanLocalMods = (directory: string) =>
  invoke<LocalImportPlan>("profile_local_import_preview", { directory });
export const previewRepair = (profileId: string, revision: string) =>
  invoke<string[]>("profile_repair_preview", { profileId, revision });
export const applyRepair = (
  profileId: string,
  revision: string,
  files: string[],
) => invoke<string>("profile_repair_apply", { profileId, revision, files });
export const importLocalMods = (
  revision: string,
  items: string[],
  profileId: string,
  name: string,
) =>
  invoke<string>("profile_local_import_apply", {
    revision,
    items,
    profileId,
    name,
  });
export const countLegacyProfiles = () =>
  invoke<number>("profile_migration_pending");
export const migrateLegacyProfiles = () => invoke<string>("profile_migrate");
export const createProfile = (name: string) =>
  invoke<Profile>("profile_create", { name });
export const renameProfile = (profileId: string, name: string) =>
  invoke<void>("profile_rename", { profileId, name });
export const copyProfile = (
  profileId: string,
  destinationId: string,
  name: string,
) => invoke<string>("profile_copy", { profileId, destinationId, name });
export const listProfileMods = (profileId: string) =>
  invoke<InstalledMod[]>("profile_mods", { profileId });
export const listModSettings = (profileId: string) =>
  invoke<string[]>("profile_mod_settings", { profileId });
export const readModSetting = (profileId: string, name: string) =>
  invoke<ModSetting>("profile_mod_setting_read", { profileId, name });
export const saveModSetting = (
  profileId: string,
  name: string,
  revision: string,
  text: string,
) =>
  invoke<string>("profile_mod_setting_save", {
    profileId,
    name,
    revision,
    text,
  });
export const getModSettingsForm = (profileId: string, target: InstalledMod) =>
  invoke<ModSettingsForm>("profile_mod_form", { profileId, target });
export const scanModSettings = (profileId: string) =>
  invoke<Record<string, SettingAvailability>>("profile_mod_settings_scan", {
    profileId,
  });
export const saveModSettingsForm = (
  profileId: string,
  target: SettingFormTarget,
  changes: SettingEdit[],
) => invoke<FormFile>("profile_mod_form_save", { profileId, target, changes });
export const exportModPreset = (
  profileId: string,
  target: SettingFormTarget,
  fields: SettingKey[],
) =>
  invoke<boolean>("profile_mod_preset_export", { profileId, target, fields });
export const previewModPreset = (
  profileId: string,
  target: SettingFormTarget,
) =>
  invoke<PresetDiff[] | null>("profile_mod_preset_preview", {
    profileId,
    target,
  });
export const checkModUpdates = (profileId: string, item: InstalledMod) =>
  invoke<UpdateOptions>("profile_mod_updates", {
    profileId,
    localPath: item.localPath,
    package: {
      namespace: item.namespace,
      name: item.name,
      version: null,
    } satisfies PackageRef,
  });
export const previewProfileChange = (
  profileId: string,
  item: InstalledMod,
  kind: ChangeKind,
  version: string | null = null,
) =>
  invoke<ChangePlan>("profile_change_preview", {
    profileId,
    package: {
      namespace: item.namespace,
      name: item.name,
      version,
    } satisfies PackageRef,
    kind,
  });
export const applyProfileChange = (plan: ChangePlan) =>
  invoke<string>("profile_change_apply", {
    profileId: plan.profileId,
    revision: plan.revision,
  });
export const previewInstall = (
  profileId: string,
  packageRef: PackageRef,
  libraryId?: string,
) =>
  invoke<InstallPlan>("install_preview", {
    profileId,
    package: packageRef,
    libraryId,
  });
export const applyInstall = (plan: InstallPlan) =>
  invoke<string>("install_apply", {
    profileId: plan.profileId,
    revision: plan.revision,
  });
export const launchModded = (directory: string, profileId: string) =>
  invoke<string>("game_launch", { directory, profileId });
export const readProfileLog = (profileId: string) =>
  invoke<ProfileLog>("profile_log", { profileId });
export const cancelTask = (taskId: string) =>
  invoke<boolean>("task_cancel", { taskId });
