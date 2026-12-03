use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use lcmm_common::{AppError, Stage, TaskCtx};
use lcmm_steam::VanillaStatus;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    LOG, PRELOADER, ProfileLog, Store,
    packages::{PROXY_SHA, PROXY_SOURCE, sha256_file},
    read_json, write_json,
};

pub(super) const JOURNAL: &str = "deployment.json";
const PROXY: &str = "winhttp.dll";
const CONFIG: &str = "doorstop_config.ini";
const VERSION: &str = ".doorstop_version";
const DOORSTOP_VERSION: &[u8] = b"4.5.0";
const SAFE_CONFIG: &[u8] = b"[General]\r\nenabled=false\r\nignore_disable_switch=false\r\n";
const START_TIMEOUT: Duration = Duration::from_secs(75);

#[derive(Deserialize, Serialize)]
struct Deployment {
    schema: u32,
    id: Uuid,
    directory: PathBuf,
    pending_until: Option<u64>,
}

pub(super) fn ensure_stopped() -> Result<(), AppError> {
    if lcmm_steam::game_running().map_err(|_| AppError::GameUnavailable)? {
        return Err(AppError::GameAlreadyRunning);
    }
    Ok(())
}

pub(super) fn launch(
    store: &Store,
    directory: &Path,
    runtime: &Path,
    legacy: bool,
    task: &TaskCtx,
) -> Result<(), AppError> {
    ensure_stopped()?;
    recover(store, false)?;
    task.check_cancelled()?;
    let game = lcmm_steam::detect(Some(directory)).map_err(|_| AppError::GameUnavailable)?;
    match game.vanilla_status {
        VanillaStatus::Ready => {}
        VanillaStatus::Doorstop4
            if sha256_file(&game.directory.join(PROXY)).ok().as_deref() == Some(PROXY_SHA) => {}
        _ => return Err(AppError::BootstrapConflict),
    }
    let preloader = runtime.join(PRELOADER);
    if !preloader.is_file() {
        return Err(AppError::ProfileIncomplete);
    }
    let before = log_modified(runtime);
    task.begin_commit(Stage::Preparing)?;

    let result = (|| {
        if game.vanilla_status == VanillaStatus::Ready {
            let mut deployment = deploy(store, &game.directory, &runtime.join(PROXY_SOURCE))?;
            deployment.pending_until = Some(now().saturating_add(START_TIMEOUT.as_secs()));
            write_json(&store.root.join(JOURNAL), &deployment)
                .map_err(|_| AppError::RecoveryConflict)?;
        }
        task.progress(Stage::Starting, 0, None, false);
        lcmm_steam::launch_modded(&game.directory, &preloader)
            .map_err(|_| AppError::LaunchFailed)?;
        wait_for_game(runtime, before, legacy, task)
    })();
    task.progress(Stage::Cleaning, 0, None, false);
    recover(store, true)?;
    result
}

fn wait_for_game(
    runtime: &Path,
    before: Option<SystemTime>,
    legacy: bool,
    task: &TaskCtx,
) -> Result<(), AppError> {
    let deadline = Instant::now() + START_TIMEOUT;
    loop {
        if lcmm_steam::game_running().map_err(|_| AppError::GameUnavailable)? {
            break;
        }
        if Instant::now() >= deadline {
            return Err(AppError::LaunchTimedOut);
        }
        thread::sleep(Duration::from_millis(350));
    }

    task.progress(Stage::Running, 0, None, false);
    loop {
        if !lcmm_steam::game_running().map_err(|_| AppError::GameUnavailable)? {
            break;
        }
        thread::sleep(Duration::from_millis(750));
    }
    let log = read_log(runtime)?;
    let confirmed = if legacy {
        log.more_company_loaded
    } else {
        log.chainloader_started && log.plugin_load_errors == 0
    };
    if log_modified(runtime) != before && confirmed {
        Ok(())
    } else {
        Err(AppError::ModNotLoaded)
    }
}

fn deploy(store: &Store, directory: &Path, proxy: &Path) -> Result<Deployment, AppError> {
    let conflict = AppError::BootstrapConflict;
    for name in [PROXY, CONFIG, VERSION, "version.dll", "winmm.dll"] {
        match fs::symlink_metadata(directory.join(name)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            _ => return Err(conflict),
        }
    }
    if sha256_file(proxy).ok().as_deref() != Some(PROXY_SHA) {
        return Err(AppError::ProfileIncomplete);
    }
    let deployment = Deployment {
        schema: 1,
        id: Uuid::new_v4(),
        directory: directory.to_owned(),
        pending_until: None,
    };
    write_json(&store.root.join(JOURNAL), &deployment).map_err(|_| AppError::RecoveryConflict)?;

    let stage = deployment.stage_directory();
    fs::create_dir(&stage).map_err(|_| conflict)?;
    // Publish the disabled config before the proxy, so a normal Steam launch stays vanilla.
    publish(&stage, &directory.join(CONFIG), SAFE_CONFIG).map_err(|_| conflict)?;
    publish(&stage, &directory.join(VERSION), DOORSTOP_VERSION).map_err(|_| conflict)?;
    let bytes = fs::read(proxy).map_err(|_| AppError::ProfileIncomplete)?;
    publish(&stage, &directory.join(PROXY), &bytes).map_err(|_| conflict)?;
    Ok(deployment)
}

impl Deployment {
    fn stage_directory(&self) -> PathBuf {
        self.directory.join(format!(".lcmm-bootstrap-{}", self.id))
    }
}

fn publish(stage: &Path, destination: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(stage)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(destination)?;
    Ok(())
}

pub(super) fn recover(store: &Store, owns_operation: bool) -> Result<(), AppError> {
    let journal = store.root.join(JOURNAL);
    let deployment: Deployment = match read_json(&journal) {
        Ok(deployment) => deployment,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(AppError::RecoveryConflict),
    };
    ensure_stopped()?;
    if !owns_operation
        && deployment
            .pending_until
            .is_some_and(|deadline| now() < deadline)
    {
        return Err(AppError::RecoveryPending);
    }
    if deployment.schema != 1 || lcmm_steam::detect(Some(&deployment.directory)).is_err() {
        return Err(AppError::RecoveryConflict);
    }
    cleanup_owned_files(&deployment)?;
    fs::remove_file(journal).map_err(|_| AppError::RecoveryConflict)
}

fn cleanup_owned_files(deployment: &Deployment) -> Result<(), AppError> {
    let conflict = AppError::RecoveryConflict;
    // Remove the proxy first. Any unfamiliar contents at either path belong to the user.
    for name in [PROXY, VERSION, CONFIG] {
        let path = deployment.directory.join(name);
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Ok(metadata) if metadata.is_file() && !is_reparse(&metadata) => {}
            _ => return Err(conflict),
        }
        let matches = match name {
            PROXY => sha256_file(&path).ok().as_deref() == Some(PROXY_SHA),
            VERSION => fs::read(&path).is_ok_and(|bytes| bytes == DOORSTOP_VERSION),
            _ => fs::read(&path).is_ok_and(|bytes| bytes == SAFE_CONFIG),
        };
        if !matches {
            return Err(conflict);
        }
        fs::remove_file(path).map_err(|_| conflict)?;
    }
    match fs::remove_dir_all(deployment.stage_directory()) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(conflict),
    }
}

#[cfg(windows)]
pub(super) fn is_reparse(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & 0x400 != 0
}

#[cfg(not(windows))]
pub(super) fn is_reparse(metadata: &fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn log_modified(runtime: &Path) -> Option<SystemTime> {
    fs::metadata(runtime.join(LOG)).ok()?.modified().ok()
}

pub(super) fn read_log(runtime: &Path) -> Result<ProfileLog, AppError> {
    let file = match fs::File::open(runtime.join(LOG)) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(ProfileLog {
                more_company_loaded: false,
                chainloader_started: false,
                plugin_load_attempts: 0,
                plugin_load_errors: 0,
                lines: Vec::new(),
            });
        }
        Err(_) => return Err(AppError::DataUnavailable),
    };
    let mut bytes = Vec::new();
    file.take(512 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|_| AppError::DataUnavailable)?;
    let text = String::from_utf8_lossy(&bytes);
    let chainloader_started = text.contains("Chainloader startup complete");
    let plugin_load_attempts = loader_messages(&text, "Loading [");
    let plugin_load_errors = loader_messages(&text, "Error loading [");
    let plugin_logged = text.lines().any(|line| {
        line.strip_prefix('[')
            .and_then(|line| line.split_once(']'))
            .and_then(|(entry, _)| entry.split_once(':'))
            .is_some_and(|(_, name)| name.trim() == "MoreCompany")
    });
    let more_company_loaded = chainloader_started
        && plugin_logged
        && text.contains("Loading [MoreCompany 1.14.0]")
        && !text.contains("Error loading [MoreCompany");
    let mut lines = Vec::new();
    if text.contains("BepInEx 5.4.23.5") {
        lines.push("BepInEx 5.4.23.5".to_owned());
    }
    if more_company_loaded {
        lines.push("Loading [MoreCompany 1.14.0]".to_owned());
    }
    if chainloader_started {
        lines.push("Chainloader startup complete".to_owned());
    }
    Ok(ProfileLog {
        more_company_loaded,
        chainloader_started,
        plugin_load_attempts,
        plugin_load_errors,
        lines,
    })
}

fn loader_messages(text: &str, message: &str) -> usize {
    text.lines()
        .filter(|line| {
            line.strip_prefix('[')
                .and_then(|line| line.split_once(']'))
                .and_then(|(source, text)| source.split_once(':').map(|(_, name)| (name, text)))
                .is_some_and(|(name, text)| {
                    name.trim() == "BepInEx" && text.trim_start().starts_with(message)
                })
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovers_after_stopping_between_config_and_proxy_publication() {
        let game = tempfile::tempdir().unwrap();
        let deployment = Deployment {
            schema: 1,
            id: Uuid::new_v4(),
            directory: game.path().to_owned(),
            pending_until: None,
        };
        fs::create_dir(deployment.stage_directory()).unwrap();
        fs::write(deployment.stage_directory().join("partial"), [1]).unwrap();
        fs::write(game.path().join(CONFIG), SAFE_CONFIG).unwrap();
        fs::write(game.path().join("user.cfg"), b"untouched").unwrap();

        cleanup_owned_files(&deployment).unwrap();

        assert!(!game.path().join(CONFIG).exists());
        assert!(!deployment.stage_directory().exists());
        assert_eq!(
            fs::read(game.path().join("user.cfg")).unwrap(),
            b"untouched"
        );
    }

    #[test]
    fn recovery_keeps_external_bootstrap_files() {
        let game = tempfile::tempdir().unwrap();
        let deployment = Deployment {
            schema: 1,
            id: Uuid::new_v4(),
            directory: game.path().to_owned(),
            pending_until: None,
        };
        fs::write(game.path().join(PROXY), b"not our dll").unwrap();

        assert_eq!(
            cleanup_owned_files(&deployment),
            Err(AppError::RecoveryConflict)
        );
        assert_eq!(fs::read(game.path().join(PROXY)).unwrap(), b"not our dll");
    }

    #[test]
    fn temporary_publication_cannot_overwrite_a_preexisting_loader() {
        let game = tempfile::tempdir().unwrap();
        let stage = tempfile::tempdir_in(game.path()).unwrap();
        let proxy = game.path().join(PROXY);
        fs::write(&proxy, b"user loader").unwrap();
        assert!(publish(stage.path(), &proxy, b"prototype loader").is_err());
        assert_eq!(fs::read(proxy).unwrap(), b"user loader");
        publish(stage.path(), &game.path().join(CONFIG), SAFE_CONFIG).unwrap();
        assert_eq!(fs::read(game.path().join(CONFIG)).unwrap(), SAFE_CONFIG);
    }

    #[test]
    fn verifies_logs_from_the_plugin_without_exposing_log_contents() {
        let runtime = tempfile::tempdir().unwrap();
        let log = runtime.path().join(LOG);
        fs::create_dir_all(log.parent().unwrap()).unwrap();
        let attempt = "[Info   :   BepInEx] Loading [MoreCompany 1.14.0]\n[Message: BepInEx] Chainloader startup complete\n";
        fs::write(&log, attempt).unwrap();
        assert!(!read_log(runtime.path()).unwrap().more_company_loaded);
        fs::write(
            &log,
            format!("{attempt}[Info   :MoreCompany] private local path and diagnostic\n"),
        )
        .unwrap();
        let summarized = read_log(runtime.path()).unwrap();
        assert!(summarized.more_company_loaded);
        assert!(!summarized.lines.join("\n").contains("private"));
    }
}
