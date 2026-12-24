use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use lcmm_catalog::{Catalog, PackageRef};
use lcmm_common::{AppError, TaskControl, TaskCtx, TaskFinished, TaskState};
use lcmm_install::{
    ChangeKind, ChangePlan, FieldEdit, FieldKey, FormFile, FormTarget, InstallPreview,
    InstalledMod, LaunchError, LocalImportPlan, ModForm, ModTarget, PREVIEW_REVISION, PlanError,
    PresetDiff, Profile, ProfileLog, ResolvedPlan, SettingAvailability, SharedExport,
    SharedImportPlan, SharedLibrary, Store, UpdateOptions,
};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow, async_runtime};
use tauri_plugin_dialog::DialogExt;
use uuid::Uuid;

use crate::portable;

pub struct Prototype {
    store: Store,
    active: Arc<Mutex<Option<ActiveTask>>>,
    approved: Mutex<Option<ResolvedPlan>>,
    approved_change: Mutex<Option<ChangePlan>>,
    approved_import: Mutex<Option<LocalImportPlan>>,
    approved_shared: Mutex<(Uuid, Option<SharedImportPlan>)>,
    dropped_share: Mutex<Option<(Uuid, PathBuf)>>,
}

struct ActiveTask {
    id: Uuid,
    control: Arc<TaskControl>,
}

impl Prototype {
    pub fn new(root: PathBuf) -> Self {
        Self {
            store: Store::new(root),
            active: Arc::default(),
            approved: Mutex::new(None),
            approved_change: Mutex::new(None),
            approved_import: Mutex::new(None),
            approved_shared: Mutex::default(),
            dropped_share: Mutex::new(None),
        }
    }

    pub fn profile_runtime(&self, id: Uuid) -> Result<PathBuf, AppError> {
        self.store.profile_runtime(id)
    }

    pub fn navigator_bridge_state(
        &self,
        id: Uuid,
        bundled: &[u8],
    ) -> Result<lcmm_install::BridgeState, AppError> {
        self.store.navigator_bridge_state(id, bundled)
    }

    pub fn install_navigator_bridge(&self, id: Uuid, bundled: &[u8]) -> Result<(), AppError> {
        self.store.install_navigator_bridge(id, bundled)
    }

    pub fn note_share_drop(&self, paths: &[PathBuf]) -> Option<Uuid> {
        let mut archives = paths.iter().filter(|path| is_share_archive(path));
        let path = archives.next()?;
        if archives.next().is_some() {
            return None;
        }
        let mut pending = self.dropped_share.lock().ok()?;
        let id = Uuid::new_v4();
        *pending = Some((id, path.clone()));
        Some(id)
    }

    fn take_share_drop(&self, id: Uuid) -> Result<PathBuf, AppError> {
        let mut pending = self
            .dropped_share
            .lock()
            .map_err(|_| AppError::OperationFailed)?;
        if pending.as_ref().is_none_or(|(token, _)| *token != id) {
            return Err(AppError::ShareInvalid);
        }
        pending
            .take()
            .map(|(_, path)| path)
            .ok_or(AppError::ShareInvalid)
    }

    fn start(
        &self,
        app: AppHandle,
        work: impl FnOnce(Store, &TaskCtx) -> Result<(), AppError> + Send + 'static,
    ) -> Result<Uuid, AppError> {
        let mut slot = self.active.lock().map_err(|_| AppError::OperationFailed)?;
        if slot.is_some() {
            return Err(AppError::OperationBusy);
        }
        let id = Uuid::new_v4();
        let control = Arc::new(TaskControl::default());
        *slot = Some(ActiveTask {
            id,
            control: control.clone(),
        });
        let emitter = app.clone();
        let store = self.store.clone();
        let active = self.active.clone();
        let task = TaskCtx {
            id,
            control,
            emit: Box::new(move |progress| {
                let _ = emitter.emit("task:progress", progress);
            }),
        };
        async_runtime::spawn(async move {
            let result = async_runtime::spawn_blocking(move || work(store, &task))
                .await
                .unwrap_or(Err(AppError::OperationFailed));
            if let Ok(mut slot) = active.lock() {
                *slot = None;
            }
            let state = match result {
                Ok(()) => TaskState::Succeeded,
                Err(AppError::Cancelled) => TaskState::Cancelled,
                Err(_) => TaskState::Failed,
            };
            let _ = app.emit(
                "task:finished",
                TaskFinished {
                    task_id: id,
                    state,
                    error: result.err(),
                },
            );
        });
        Ok(id)
    }
}

pub(crate) async fn blocking<R: Send + 'static, E: From<AppError> + Send + 'static>(
    work: impl FnOnce() -> Result<R, E> + Send + 'static,
) -> Result<R, E> {
    async_runtime::spawn_blocking(work)
        .await
        .map_err(|_| E::from(AppError::OperationFailed))?
}

#[tauri::command]
pub async fn shared_library_list(state: State<'_, Prototype>) -> Result<SharedLibrary, AppError> {
    let store = state.store.clone();
    blocking(move || store.list_shared_library()).await
}

#[tauri::command]
pub async fn shared_library_remove(
    state: State<'_, Prototype>,
    id: String,
) -> Result<(), AppError> {
    let store = state.store.clone();
    blocking(move || store.remove_shared_package(&id)).await
}

#[tauri::command]
pub async fn profile_create(
    state: State<'_, Prototype>,
    name: String,
) -> Result<Profile, AppError> {
    let store = state.store.clone();
    blocking(move || store.create_profile(&name)).await
}

#[tauri::command]
pub async fn profile_rename(
    state: State<'_, Prototype>,
    profile_id: Uuid,
    name: String,
) -> Result<(), AppError> {
    let store = state.store.clone();
    blocking(move || store.rename_profile(profile_id, &name)).await
}

#[tauri::command]
pub async fn profile_list(state: State<'_, Prototype>) -> Result<Vec<Profile>, AppError> {
    let store = state.store.clone();
    blocking(move || {
        match store.recover_startup() {
            Ok(())
            | Err(
                AppError::OperationBusy | AppError::GameAlreadyRunning | AppError::RecoveryPending,
            ) => {}
            Err(error) => return Err(error),
        }
        store.list_profiles()
    })
    .await
}

#[tauri::command]
pub async fn profile_log(
    state: State<'_, Prototype>,
    profile_id: Uuid,
) -> Result<ProfileLog, AppError> {
    let store = state.store.clone();
    blocking(move || store.log(profile_id)).await
}

#[tauri::command]
pub fn profile_copy(
    app: AppHandle,
    state: State<'_, Prototype>,
    profile_id: Uuid,
    destination_id: Uuid,
    name: String,
) -> Result<Uuid, AppError> {
    state.start(app, move |store, task| {
        store.duplicate_profile(profile_id, destination_id, &name, task)
    })
}

#[tauri::command]
pub fn profile_delete(
    app: AppHandle,
    state: State<'_, Prototype>,
    profile_id: Uuid,
) -> Result<Uuid, AppError> {
    state.start(app, move |store, task| {
        store.delete_profile(profile_id, task)
    })
}

#[tauri::command]
pub async fn profile_migration_pending(state: State<'_, Prototype>) -> Result<usize, AppError> {
    let store = state.store.clone();
    blocking(move || match portable::legacy_directory() {
        Some(legacy) => store.pending_migration(&legacy),
        None => Ok(0),
    })
    .await
}

#[tauri::command]
pub fn profile_migrate(app: AppHandle, state: State<'_, Prototype>) -> Result<Uuid, AppError> {
    let legacy = portable::legacy_directory().ok_or(AppError::DataUnavailable)?;
    state.start(app, move |store, task| {
        store.migrate_profiles(&legacy, task)
    })
}

#[tauri::command]
pub async fn profile_mods(
    state: State<'_, Prototype>,
    profile_id: Uuid,
) -> Result<Vec<InstalledMod>, AppError> {
    let store = state.store.clone();
    blocking(move || store.installed_mods(profile_id)).await
}

#[tauri::command]
pub async fn profile_mod_settings(
    state: State<'_, Prototype>,
    profile_id: Uuid,
) -> Result<Vec<String>, AppError> {
    let store = state.store.clone();
    blocking(move || store.list_mod_settings(profile_id)).await
}

#[tauri::command]
pub async fn profile_mod_setting_read(
    state: State<'_, Prototype>,
    profile_id: Uuid,
    name: String,
) -> Result<lcmm_install::ModSetting, AppError> {
    let store = state.store.clone();
    blocking(move || store.read_mod_setting(profile_id, &name)).await
}

#[tauri::command]
pub async fn profile_mod_setting_save(
    state: State<'_, Prototype>,
    profile_id: Uuid,
    name: String,
    revision: String,
    text: String,
) -> Result<String, AppError> {
    let store = state.store.clone();
    blocking(move || store.save_mod_setting(profile_id, &name, &revision, &text)).await
}

#[tauri::command]
pub async fn profile_mod_form(
    state: State<'_, Prototype>,
    profile_id: Uuid,
    target: ModTarget,
) -> Result<ModForm, AppError> {
    let store = state.store.clone();
    blocking(move || store.mod_form(profile_id, &target)).await
}

#[tauri::command]
pub async fn profile_mod_settings_scan(
    state: State<'_, Prototype>,
    profile_id: Uuid,
) -> Result<BTreeMap<String, SettingAvailability>, AppError> {
    let store = state.store.clone();
    blocking(move || store.scan_mod_settings(profile_id)).await
}

#[tauri::command]
pub async fn profile_mod_form_save(
    state: State<'_, Prototype>,
    profile_id: Uuid,
    target: FormTarget,
    changes: Vec<FieldEdit>,
) -> Result<FormFile, AppError> {
    let store = state.store.clone();
    blocking(move || store.save_mod_form(profile_id, &target, &changes)).await
}

#[tauri::command]
pub async fn profile_mod_preset_export(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, Prototype>,
    profile_id: Uuid,
    target: FormTarget,
    fields: Vec<FieldKey>,
) -> Result<bool, AppError> {
    let store = state.store.clone();
    blocking(move || {
        let bytes = store.make_mod_preset(profile_id, &target, &fields)?;
        let Some(file) = app
            .dialog()
            .file()
            .set_parent(&window)
            .add_filter("模组设置预设", &["json"])
            .set_file_name("LCMM-mod-settings.json")
            .set_title("导出模组设置")
            .blocking_save_file()
        else {
            return Ok(false);
        };
        let path = file.into_path().map_err(|_| AppError::DataUnavailable)?;
        let directory = path.parent().ok_or(AppError::DataUnavailable)?;
        let mut staged =
            tempfile::NamedTempFile::new_in(directory).map_err(|_| AppError::DataUnavailable)?;
        staged
            .write_all(&bytes)
            .map_err(|_| AppError::DataUnavailable)?;
        staged
            .as_file()
            .sync_all()
            .map_err(|_| AppError::DataUnavailable)?;
        staged
            .persist(path)
            .map_err(|_| AppError::DataUnavailable)?;
        Ok(true)
    })
    .await
}

#[tauri::command]
pub async fn profile_mod_preset_preview(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, Prototype>,
    profile_id: Uuid,
    target: FormTarget,
) -> Result<Option<Vec<PresetDiff>>, AppError> {
    let store = state.store.clone();
    blocking(move || {
        let Some(file) = app
            .dialog()
            .file()
            .set_parent(&window)
            .add_filter("模组设置预设", &["json"])
            .set_title("导入模组设置")
            .blocking_pick_file()
        else {
            return Ok(None);
        };
        let path = file.into_path().map_err(|_| AppError::DataUnavailable)?;
        store
            .preview_mod_preset(profile_id, &target, &path)
            .map(Some)
    })
    .await
}

#[tauri::command]
pub async fn profile_local_import_preview(
    state: State<'_, Prototype>,
    directory: PathBuf,
) -> Result<LocalImportPlan, AppError> {
    let store = state.store.clone();
    let plan = blocking(move || store.preview_local_import(&directory)).await?;
    *state
        .approved_import
        .lock()
        .map_err(|_| AppError::OperationFailed)? = Some(plan.clone());
    Ok(plan)
}

fn approved_local(state: &Prototype, revision: Uuid) -> Result<LocalImportPlan, AppError> {
    state
        .approved_import
        .lock()
        .map_err(|_| AppError::OperationFailed)?
        .as_ref()
        .filter(|plan| plan.revision == revision)
        .cloned()
        .ok_or(AppError::LocalImportChanged)
}

#[tauri::command]
pub async fn profile_repair_preview(
    state: State<'_, Prototype>,
    revision: Uuid,
    profile_id: Uuid,
) -> Result<Vec<String>, AppError> {
    let store = state.store.clone();
    let local = approved_local(&state, revision)?;
    blocking(move || store.preview_profile_repair(profile_id, &local)).await
}

#[tauri::command]
pub fn profile_repair_apply(
    app: AppHandle,
    state: State<'_, Prototype>,
    revision: Uuid,
    profile_id: Uuid,
    files: Vec<String>,
) -> Result<Uuid, AppError> {
    let local = approved_local(&state, revision)?;
    state.start(app, move |store, task| {
        store.repair_profile(profile_id, &local, &files, task)
    })
}

#[tauri::command]
pub fn profile_local_import_apply(
    app: AppHandle,
    state: State<'_, Prototype>,
    revision: Uuid,
    items: Vec<String>,
    profile_id: Uuid,
    name: String,
) -> Result<Uuid, AppError> {
    let plan = approved_local(&state, revision)?;
    state.start(app, move |store, task| {
        store.apply_local_import(&plan, &items, profile_id, &name, task)
    })
}

#[tauri::command]
pub async fn profile_mod_updates(
    state: State<'_, Prototype>,
    catalog: State<'_, Arc<Catalog>>,
    profile_id: Uuid,
    package: PackageRef,
    local_path: Option<String>,
) -> Result<UpdateOptions, AppError> {
    let store = state.store.clone();
    let catalog = catalog.inner().clone();
    blocking(move || store.check_updates(profile_id, &package, local_path.as_deref(), &catalog))
        .await
}

#[tauri::command]
pub async fn profile_share_export_preview(
    state: State<'_, Prototype>,
    profile_id: Uuid,
) -> Result<SharedExport, AppError> {
    let store = state.store.clone();
    blocking(move || store.preview_shared_export(profile_id)).await
}

fn is_share_archive(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("lcmm"))
}

fn share_export_filename(store: &Store, profile_id: Uuid) -> Result<String, AppError> {
    let name = store.profile_name(profile_id)?;
    let sanitized = name.replace(
        |character: char| {
            character.is_control()
                || matches!(
                    character,
                    '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
                )
        },
        "_",
    );
    let name = sanitized.trim_end_matches([' ', '.']);
    let name = if name.is_empty() { "profile" } else { name };
    let mut filename = format!("LCMM-{name}");
    if !is_share_archive(Path::new(&filename)) {
        filename.push_str(".lcmm");
    }
    Ok(filename)
}

#[tauri::command]
pub async fn profile_share_export_save(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, Prototype>,
    profile_id: Uuid,
    settings: Vec<String>,
    songs: Option<Vec<String>>,
) -> Result<bool, AppError> {
    let store = state.store.clone();
    blocking(move || {
        let filename = share_export_filename(&store, profile_id)?;
        let mut dialog = app
            .dialog()
            .file()
            .set_parent(&window)
            .add_filter("LCMM 配置分享文件", &["lcmm"])
            .set_title("导出配置分享文件")
            .set_file_name(filename);
        if let Ok(documents) = app.path().document_dir() {
            dialog = dialog.set_directory(documents);
        }
        let path = dialog
            .blocking_save_file()
            .map(|file| file.into_path().map_err(|_| AppError::DataUnavailable))
            .transpose()?;
        save_share_archive(
            &store,
            profile_id,
            &settings,
            songs.as_deref().unwrap_or_default(),
            path,
        )
    })
    .await
}

fn save_share_archive(
    store: &Store,
    profile_id: Uuid,
    settings: &[String],
    songs: &[String],
    path: Option<PathBuf>,
) -> Result<bool, AppError> {
    let Some(mut path) = path else {
        return Ok(false);
    };
    if !is_share_archive(&path) {
        let mut name = path
            .file_name()
            .ok_or(AppError::DataUnavailable)?
            .to_os_string();
        name.push(".lcmm");
        path.set_file_name(name);
    }
    store.export_shared_archive_with_songs(profile_id, settings, songs, &path)?;
    Ok(true)
}

#[tauri::command]
pub async fn profile_share_import_preview(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, Prototype>,
    catalog: State<'_, Arc<Catalog>>,
    dropped: Option<Uuid>,
    directory: Option<PathBuf>,
) -> Result<Option<SharedImportPlan>, PlanError> {
    let store = state.store.clone();
    let catalog = catalog.inner().clone();
    let pending = dropped.map(|id| state.take_share_drop(id)).transpose()?;
    let request = Uuid::new_v4();
    *state
        .approved_shared
        .lock()
        .map_err(|_| AppError::OperationFailed)? = (request, None);
    let result = blocking(move || {
        let path = match pending {
            Some(path) => path,
            None => {
                let Some(file) = app
                    .dialog()
                    .file()
                    .set_parent(&window)
                    .add_filter("LCMM 配置分享文件", &["lcmm", "json"])
                    .set_title("打开配置分享文件")
                    .blocking_pick_file()
                else {
                    return Ok(None);
                };
                file.into_path().map_err(|_| AppError::DataUnavailable)?
            }
        };
        store
            .preview_shared_file_for_game(&path, &catalog, directory.as_deref())
            .map(Some)
    })
    .await?;
    let mut approval = state
        .approved_shared
        .lock()
        .map_err(|_| AppError::OperationFailed)?;
    if approval.0 == request {
        approval.1 = result.clone();
    }
    Ok(result)
}

#[tauri::command]
pub fn profile_share_import_apply(
    app: AppHandle,
    state: State<'_, Prototype>,
    revision: Uuid,
    profile_id: Uuid,
    name: String,
    include_local: Option<bool>,
) -> Result<Uuid, AppError> {
    let mut plan = state
        .approved_shared
        .lock()
        .map_err(|_| AppError::OperationFailed)?
        .1
        .as_ref()
        .filter(|plan| plan.revision == revision)
        .cloned()
        .ok_or(AppError::InstallPlanChanged)?;
    if !include_local.unwrap_or(false) {
        plan.omit_local_files();
    }
    state.start(app, move |store, task| {
        store.import_shared(&plan, profile_id, &name, task)
    })
}

#[tauri::command]
pub async fn profile_change_preview(
    state: State<'_, Prototype>,
    catalog: State<'_, Arc<Catalog>>,
    profile_id: Uuid,
    package: PackageRef,
    kind: ChangeKind,
) -> Result<ChangePlan, PlanError> {
    let store = state.store.clone();
    let catalog = catalog.inner().clone();
    let plan = blocking(move || store.preview_change(profile_id, &package, kind, &catalog)).await?;
    *state
        .approved_change
        .lock()
        .map_err(|_| AppError::OperationFailed)? = Some(plan.clone());
    Ok(plan)
}

#[tauri::command]
pub fn profile_change_apply(
    app: AppHandle,
    state: State<'_, Prototype>,
    profile_id: Uuid,
    revision: Uuid,
) -> Result<Uuid, AppError> {
    let plan = state
        .approved_change
        .lock()
        .map_err(|_| AppError::OperationFailed)?
        .as_ref()
        .filter(|plan| plan.profile_id == profile_id && plan.revision == revision)
        .cloned()
        .ok_or(AppError::InstallPlanChanged)?;
    state.start(app, move |store, task| store.apply_change(&plan, task))
}

#[tauri::command]
pub async fn install_preview(
    state: State<'_, Prototype>,
    catalog: State<'_, Arc<Catalog>>,
    profile_id: Uuid,
    package: Option<PackageRef>,
    link: Option<String>,
    library_id: Option<String>,
) -> Result<InstallPreview, PlanError> {
    let store = state.store.clone();
    let catalog = catalog.inner().clone();
    let preview = blocking(move || {
        if let Some(archive) = library_id {
            let request = package
                .filter(|_| link.is_none())
                .ok_or(AppError::CatalogInvalidQuery)?;
            return store
                .preview_library_install(profile_id, &request, &archive, &catalog)
                .map(InstallPreview::Resolved);
        }
        let root = match (package, link) {
            (None, None) => {
                return store
                    .preview(profile_id)
                    .map(InstallPreview::Legacy)
                    .map_err(Into::into);
            }
            (Some(package), None) => {
                return store
                    .preview_requested(profile_id, &package, &catalog)
                    .map(InstallPreview::Resolved);
            }
            (None, Some(link)) => catalog.resolve_link(&link, false)?.data,
            (Some(_), Some(_)) => return Err(AppError::CatalogInvalidQuery.into()),
        };
        store
            .preview_resolved(profile_id, root, &catalog)
            .map(InstallPreview::Resolved)
    })
    .await?;
    if let InstallPreview::Resolved(plan) = &preview {
        *state
            .approved
            .lock()
            .map_err(|_| AppError::OperationFailed)? = Some(plan.clone());
    }
    Ok(preview)
}

#[tauri::command]
pub fn install_apply(
    app: AppHandle,
    state: State<'_, Prototype>,
    profile_id: Uuid,
    revision: String,
) -> Result<Uuid, AppError> {
    if revision == PREVIEW_REVISION {
        return state.start(app, move |store, task| {
            store.install(profile_id, &revision, task)
        });
    }
    let revision = Uuid::parse_str(&revision).map_err(|_| AppError::InstallPlanChanged)?;
    let plan = state
        .approved
        .lock()
        .map_err(|_| AppError::OperationFailed)?
        .as_ref()
        .filter(|plan| plan.profile_id == profile_id && plan.revision == revision)
        .cloned()
        .ok_or(AppError::InstallPlanChanged)?;
    state.start(app, move |store, task| store.apply_resolved(&plan, task))
}

#[tauri::command]
pub async fn game_launch(
    app: AppHandle,
    state: State<'_, Prototype>,
    directory: PathBuf,
    profile_id: Option<Uuid>,
) -> Result<Option<Uuid>, LaunchError> {
    if let Some(id) = profile_id {
        return Ok(Some(state.start(app, move |store, task| {
            store.launch_modded(&directory, id, task)
        })?));
    }
    let store = state.store.clone();
    blocking(move || store.launch_vanilla(&directory)).await?;
    Ok(None)
}

#[tauri::command]
pub fn task_cancel(state: State<'_, Prototype>, task_id: Uuid) -> Result<bool, AppError> {
    let slot = state.active.lock().map_err(|_| AppError::OperationFailed)?;
    let Some(task) = slot.as_ref().filter(|task| task.id == task_id) else {
        return Ok(false);
    };
    Ok(task.control.request_cancel())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn share_export_suggests_the_selected_profiles_filename() {
        let data = tempfile::tempdir().unwrap();
        let store = Store::new(data.path().to_path_buf());
        let cases = [
            ("周末 联机", "LCMM-周末 联机.lcmm"),
            (
                r#"甲<乙>丙:丁"戊/己\庚|辛?壬*癸. ."#,
                "LCMM-甲_乙_丙_丁_戊_己_庚_辛_壬_癸.lcmm",
            ),
            ("...", "LCMM-profile.lcmm"),
            ("CON", "LCMM-CON.lcmm"),
            ("已有后缀.LCMM", "LCMM-已有后缀.LCMM"),
        ];
        let profiles: Vec<_> = cases
            .iter()
            .map(|(name, _)| store.create_profile(name).unwrap())
            .collect();
        for (profile, (_, expected)) in profiles.iter().zip(cases) {
            assert_eq!(share_export_filename(&store, profile.id).unwrap(), expected);
        }
        assert_eq!(
            share_export_filename(&store, Uuid::new_v4()),
            Err(AppError::ProfileNotFound)
        );
    }

    #[test]
    fn share_export_keeps_custom_names_and_adds_the_extension_once() {
        let data = tempfile::tempdir().unwrap();
        let output = tempfile::tempdir().unwrap();
        let store = Store::new(data.path().to_path_buf());
        let profile = store.create_profile("联机配置").unwrap();
        let catalog = Catalog::new(data.path().join("cache/catalog"));

        assert_eq!(
            save_share_archive(&store, profile.id, &[], &[], None),
            Ok(false)
        );
        assert_eq!(std::fs::read_dir(output.path()).unwrap().count(), 0);

        for (chosen, expected) in [
            ("手动改名", "手动改名.lcmm"),
            ("自定义 分享.LCMM", "自定义 分享.LCMM"),
        ] {
            let path = Some(output.path().join(chosen));
            assert_eq!(
                save_share_archive(&store, profile.id, &[], &[], path),
                Ok(true)
            );
            let saved = output.path().join(expected);
            assert!(saved.is_file());
            assert!(store.preview_shared_file(&saved, &catalog).is_ok());
        }
        assert_eq!(std::fs::read_dir(output.path()).unwrap().count(), 2);
    }

    #[test]
    fn native_share_drop_is_single_use_and_newest_file_wins() {
        let prototype = Prototype::new(PathBuf::new());
        let first = PathBuf::from("first.lcmm");
        let second = PathBuf::from("second.LCMM");
        assert_eq!(
            prototype.note_share_drop(&[PathBuf::from("old.json")]),
            None
        );
        assert_eq!(
            prototype.note_share_drop(&[first.clone(), second.clone()]),
            None
        );
        let old = prototype.note_share_drop(&[first]).unwrap();
        let current = prototype
            .note_share_drop(std::slice::from_ref(&second))
            .unwrap();
        assert_eq!(prototype.take_share_drop(old), Err(AppError::ShareInvalid));
        assert_eq!(prototype.take_share_drop(current), Ok(second));
        assert_eq!(
            prototype.take_share_drop(current),
            Err(AppError::ShareInvalid)
        );
    }
}
