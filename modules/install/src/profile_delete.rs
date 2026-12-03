use lcmm_common::Stage;

use super::*;

pub(super) const STAGING_PREFIX: &str = "delete-profile-";

impl Store {
    pub fn delete_profile(&self, id: Uuid, task: &TaskCtx) -> Result<(), AppError> {
        let _lock = self.lock()?;
        task.check_cancelled()?;
        let profiles = self.root.join("profiles");
        require_directory(&profiles, AppError::ProfileNotFound)?;
        self.profile_file(id)?;
        if exists(&self.root.join(deployment::JOURNAL))? {
            return Err(AppError::RecoveryPending);
        }
        if exists(&self.runtime(id).with_file_name(transaction::ROLLBACK))? {
            return Err(AppError::InstallRecoveryPending);
        }
        deployment::ensure_stopped()?;

        let staging = self.root.join("staging");
        fs::create_dir_all(&staging).map_err(|_| DATA_ERROR)?;
        require_directory(&staging, DATA_ERROR)?;
        let trash = tempfile::Builder::new()
            .prefix(STAGING_PREFIX)
            .tempdir_in(staging)
            .map_err(|_| DATA_ERROR)?;
        task.begin_commit(Stage::Publishing)?;
        fs::rename(self.profile_directory(id), trash.path().join("profile"))
            .map_err(|_| DATA_ERROR)?;
        task.progress(Stage::Cleaning, 0, None, false);
        // The rename is the commit point. If file cleanup is interrupted,
        // startup can finish deleting the detached directory.
        let _ = trash.close();
        Ok(())
    }
}

pub(super) fn require_directory(path: &Path, missing: AppError) -> Result<(), AppError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() && !deployment::is_reparse(&metadata) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Err(missing),
        _ => Err(DATA_ERROR),
    }
}

fn exists(path: &Path) -> Result<bool, AppError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(DATA_ERROR),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task() -> TaskCtx {
        TaskCtx {
            id: Uuid::new_v4(),
            control: Default::default(),
            emit: Box::new(|_| {}),
        }
    }

    #[test]
    fn deletes_only_selected_profile_and_preserves_cache_and_import_source() {
        let data = tempfile::tempdir().unwrap();
        let game = tempfile::tempdir().unwrap();
        let store = Store::new(data.path().to_owned());
        let imported = store.create_profile("导入配置").unwrap();
        let retained = store.create_profile("保留配置").unwrap();
        let plugin = "BepInEx/plugins/fixture.dll";
        for directory in [store.runtime(imported.id).as_path(), game.path()] {
            let path = directory.join(plugin);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"synthetic plugin").unwrap();
        }
        let cache = data.path().join("cache/packages");
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join("fixture.zip"), b"cache").unwrap();

        store.delete_profile(imported.id, &task()).unwrap();
        assert!(!store.profile_directory(imported.id).exists());
        assert_eq!(store.list_profiles().unwrap()[0].id, retained.id);
        assert_eq!(
            fs::read(game.path().join(plugin)).unwrap(),
            b"synthetic plugin"
        );
        assert_eq!(fs::read(cache.join("fixture.zip")).unwrap(), b"cache");
        assert_eq!(
            store.delete_profile(imported.id, &task()),
            Err(AppError::ProfileNotFound)
        );
        store.delete_profile(retained.id, &task()).unwrap();
        assert!(store.list_profiles().unwrap().is_empty());
        assert!(
            fs::read_dir(data.path().join("staging"))
                .unwrap()
                .next()
                .is_none()
        );
    }

    #[test]
    fn cancelled_busy_and_pending_recovery_deletions_keep_the_profile() {
        let data = tempfile::tempdir().unwrap();
        let store = Store::new(data.path().to_owned());
        let id = store.create_profile("配置").unwrap().id;
        let cancelled = task();
        assert!(cancelled.control.request_cancel());
        assert_eq!(
            store.delete_profile(id, &cancelled),
            Err(AppError::Cancelled)
        );
        let lock = store.lock().unwrap();
        assert_eq!(
            store.delete_profile(id, &task()),
            Err(AppError::OperationBusy)
        );
        drop(lock);

        let journal = data.path().join(deployment::JOURNAL);
        fs::write(&journal, "{}").unwrap();
        assert_eq!(
            store.delete_profile(id, &task()),
            Err(AppError::RecoveryPending)
        );
        fs::remove_file(journal).unwrap();
        let rollback = store.runtime(id).with_file_name(transaction::ROLLBACK);
        fs::create_dir(&rollback).unwrap();
        assert_eq!(
            store.delete_profile(id, &task()),
            Err(AppError::InstallRecoveryPending)
        );
        assert_eq!(store.list_profiles().unwrap()[0].id, id);
    }

    #[test]
    fn startup_finishes_interrupted_cleanup_after_profile_was_detached() {
        let data = tempfile::tempdir().unwrap();
        let store = Store::new(data.path().to_owned());
        let deleted = store.create_profile("待清理配置").unwrap();
        let retained = store.create_profile("保留配置").unwrap();
        let staging = data.path().join("staging");
        let detached = staging.join(format!("{STAGING_PREFIX}{}", Uuid::new_v4()));
        fs::create_dir(&detached).unwrap();
        fs::rename(
            store.profile_directory(deleted.id),
            detached.join("profile"),
        )
        .unwrap();
        assert_eq!(store.list_profiles().unwrap()[0].id, retained.id);

        store.recover_startup().unwrap();
        assert!(!detached.exists());
        assert_eq!(store.list_profiles().unwrap()[0].id, retained.id);
    }

    #[cfg(windows)]
    #[test]
    fn a_directory_lock_keeps_the_profile_when_the_rename_fails() {
        use std::os::windows::fs::OpenOptionsExt;

        let data = tempfile::tempdir().unwrap();
        let store = Store::new(data.path().to_owned());
        let id = store.create_profile("占用测试").unwrap().id;
        // Open a directory but withhold FILE_SHARE_DELETE, so the commit fails.
        let handle = OpenOptions::new()
            .read(true)
            .custom_flags(0x0200_0000)
            .share_mode(0x0000_0003)
            .open(store.profile_directory(id))
            .unwrap();
        assert_eq!(
            store.delete_profile(id, &task()),
            Err(AppError::DataUnavailable)
        );
        assert_eq!(store.list_profiles().unwrap()[0].id, id);
        drop(handle);
        store.delete_profile(id, &task()).unwrap();
        assert!(store.list_profiles().unwrap().is_empty());
    }
}
