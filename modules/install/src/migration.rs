use std::collections::BTreeSet;

use lcmm_common::Stage;

use super::*;

impl Store {
    pub fn pending_migration(&self, legacy: &Path) -> Result<usize, AppError> {
        Ok(self.migration_ids(legacy)?.len())
    }

    pub fn migrate_profiles(&self, legacy: &Path, task: &TaskCtx) -> Result<(), AppError> {
        if self.pending_migration(legacy)? == 0 {
            return Ok(());
        }
        let _target_lock = self.lock()?;
        // Older builds already use this lock for every mutation. A shared lock keeps
        // the copy consistent and opens the original file with read-only access.
        let lock_path = legacy.join("operation.lock");
        let metadata = fs::symlink_metadata(&lock_path).map_err(|_| DATA_ERROR)?;
        if !metadata.is_file() || deployment::is_reparse(&metadata) {
            return Err(DATA_ERROR);
        }
        let legacy_lock = File::open(lock_path).map_err(|_| DATA_ERROR)?;
        legacy_lock.try_lock_shared().map_err(|error| match error {
            TryLockError::WouldBlock => AppError::OperationBusy,
            TryLockError::Error(_) => DATA_ERROR,
        })?;
        deployment::ensure_stopped()?;
        if exists(&legacy.join(deployment::JOURNAL))? {
            return Err(AppError::LegacyRecoveryPending);
        }

        let source = Store::new(legacy.to_owned());
        let omitted = BTreeSet::from([LOG.to_ascii_lowercase()]);
        self.clean_staging()?;
        let mut staged = Vec::new();
        for id in self.migration_ids(legacy)? {
            task.check_cancelled()?;
            let runtime = source.runtime(id);
            if exists(&runtime.with_file_name(transaction::ROLLBACK))? {
                return Err(AppError::LegacyRecoveryPending);
            }
            let file = source.profile_file(id)?;
            let stage = self.stage_profile(&file)?;
            if transaction::state(&runtime)?.baseline.is_some() {
                let copied = stage.path().join("runtime");
                transaction::copy_runtime(&runtime, &copied, task, &omitted, false)?;
                transaction::state(&copied)?;
            }
            staged.push((id, stage));
        }
        deployment::ensure_stopped()?;
        task.begin_commit(Stage::Publishing)?;
        // Publish complete profiles individually. A restart can retry the remainder
        // after an interrupted commit, preserving every destination that already exists.
        for (id, stage) in staged {
            self.publish_profile(stage, id)?;
        }
        Ok(())
    }

    fn migration_ids(&self, legacy: &Path) -> Result<Vec<Uuid>, AppError> {
        let profiles = legacy.join("profiles");
        for directory in [legacy, &profiles] {
            match fs::symlink_metadata(directory) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
                Ok(metadata) if metadata.is_dir() && !deployment::is_reparse(&metadata) => {}
                _ => return Err(DATA_ERROR),
            }
        }
        if legacy.canonicalize().map_err(|_| DATA_ERROR)?
            == self.root.canonicalize().map_err(|_| DATA_ERROR)?
        {
            return Ok(Vec::new());
        }
        let mut ids = Vec::new();
        for entry in fs::read_dir(profiles).map_err(|_| DATA_ERROR)? {
            let entry = entry.map_err(|_| DATA_ERROR)?;
            if let Some(id) = entry.file_name().to_str().and_then(|name| {
                Uuid::parse_str(name)
                    .ok()
                    .filter(|id| id.to_string() == name)
            }) && !exists(&self.profile_directory(id))?
            {
                ids.push(id);
            }
        }
        ids.sort_unstable();
        Ok(ids)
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
    fn migration_preserves_ids_and_leaves_existing_profiles_and_legacy_files_untouched() {
        let legacy = tempfile::tempdir().unwrap();
        let portable = tempfile::tempdir().unwrap();
        let source = Store::new(legacy.path().to_path_buf());
        let target = Store::new(portable.path().to_path_buf());
        let first = source.create_profile("旧配置一").unwrap();
        let second = source.create_profile("旧配置二").unwrap();
        let original = fs::read(source.profile_directory(second.id).join("profile.json")).unwrap();
        fs::create_dir_all(target.profile_directory(first.id)).unwrap();
        write_json(
            &target.profile_directory(first.id).join("profile.json"),
            &ProfileFile::new(first.id, "保留当前配置").unwrap(),
        )
        .unwrap();
        fs::create_dir_all(legacy.path().join("cache")).unwrap();
        fs::write(legacy.path().join("cache/discard"), b"fixture").unwrap();

        assert_eq!(target.pending_migration(legacy.path()), Ok(1));
        target.migrate_profiles(legacy.path(), &task()).unwrap();
        assert_eq!(target.pending_migration(legacy.path()), Ok(0));
        target.migrate_profiles(legacy.path(), &task()).unwrap();
        assert_eq!(target.profile(first.id).unwrap().name, "保留当前配置");
        assert_eq!(target.profile(second.id).unwrap().name, "旧配置二");
        assert_eq!(
            fs::read(source.profile_directory(second.id).join("profile.json")).unwrap(),
            original
        );
        assert!(legacy.path().join("cache/discard").is_file());
        assert!(!portable.path().join("cache").exists());
    }

    #[test]
    fn migration_respects_the_legacy_lock_and_refuses_abandoned_transactions() {
        let legacy = tempfile::tempdir().unwrap();
        let portable = tempfile::tempdir().unwrap();
        let source = Store::new(legacy.path().to_path_buf());
        let target = Store::new(portable.path().to_path_buf());
        let profile = source.create_profile("旧配置").unwrap();
        let lock = source.lock().unwrap();
        assert_eq!(
            target.migrate_profiles(legacy.path(), &task()),
            Err(AppError::OperationBusy)
        );
        drop(lock);

        let rollback = source
            .runtime(profile.id)
            .with_file_name(transaction::ROLLBACK);
        fs::create_dir(&rollback).unwrap();
        assert_eq!(
            target.migrate_profiles(legacy.path(), &task()),
            Err(AppError::LegacyRecoveryPending)
        );
        assert!(rollback.is_dir());
        assert!(target.list_profiles().unwrap().is_empty());
    }

    #[test]
    fn cancelled_migration_keeps_the_destination_empty() {
        let legacy = tempfile::tempdir().unwrap();
        let portable = tempfile::tempdir().unwrap();
        Store::new(legacy.path().to_path_buf())
            .create_profile("待复制")
            .unwrap();
        let target = Store::new(portable.path().to_path_buf());
        let task = task();
        assert!(task.control.request_cancel());
        assert_eq!(
            target.migrate_profiles(legacy.path(), &task),
            Err(AppError::Cancelled)
        );
        assert!(target.list_profiles().unwrap().is_empty());
    }
}
