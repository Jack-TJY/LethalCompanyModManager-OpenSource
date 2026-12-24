//! Files needed by older manual imports and by profiles rebuilt from shares.
use super::*;

pub(crate) const TRANSLATOR: &str = "GameTranslator.dll";
pub(crate) const BOOMBOX: &str = "CustomBoomboxTracks.dll";
pub(crate) const TRANSLATIONS: [(&str, &str); 2] = [
    ("BepInEx/config/translations/", "GameTranslator.cfg"),
    ("BepInEx/config/FontPatcher/", "lekakid.lcfontpatcher.cfg"),
];

pub(crate) fn song(path: &str) -> bool {
    path.starts_with(packages::BOOMBOX_MUSIC) && packages::audio_file(path)
}

pub(crate) fn plugin<'a>(paths: impl Iterator<Item = &'a str>, name: &str) -> Option<&'a str> {
    let mut paths = paths.filter(|path| {
        path.starts_with("BepInEx/plugins/")
            && path
                .rsplit('/')
                .next()
                .is_some_and(|file| file.eq_ignore_ascii_case(name))
    });
    let path = paths.next()?;
    paths.next().is_none().then_some(path)
}

impl LocalImportPlan {
    pub(crate) fn plugin_digest(&self, name: &str) -> Option<&str> {
        let path = plugin(self.fingerprints.keys().map(String::as_str), name)?;
        self.fingerprints.get(path).map(String::as_str)
    }
}

pub(crate) struct Support {
    pub translator: bool,
    pub boombox: bool,
    pub translation_data: bool,
    pub songs: bool,
}

impl Support {
    pub(crate) fn candidates<'a>(
        &self,
        local: &'a LocalImportPlan,
    ) -> impl Iterator<Item = &'a String> {
        local.fingerprints.keys().filter(|path| {
            let key = path.to_ascii_lowercase();
            (self.translator && key == "bepinex/core/xunity.common.dll")
                || (self.translation_data
                    && TRANSLATIONS.iter().any(|(folder, cfg)| {
                        path.starts_with(folder)
                            || path
                                .strip_prefix("BepInEx/config/")
                                .is_some_and(|name| name.eq_ignore_ascii_case(cfg))
                    }))
                || (self.boombox
                    && matches!(
                        key.as_str(),
                        "bepinex/config/boombox.cfg"
                            | "bepinex/core/naudio.dll"
                            | "bepinex/core/naudio.asio.dll"
                            | "bepinex/core/naudio.core.dll"
                            | "bepinex/core/naudio.midi.dll"
                            | "bepinex/core/naudio.wasapi.dll"
                            | "bepinex/core/naudio.winforms.dll"
                            | "bepinex/core/naudio.winmm.dll"
                    ))
                || (self.songs && song(path))
        })
    }
}

pub(super) fn missing(
    runtime: &Path,
    local: &LocalImportPlan,
    state: &transaction::RuntimeState,
) -> Result<Vec<String>, AppError> {
    if local.unsupported_loader || state.baseline.is_none() {
        return Ok(Vec::new());
    }
    let matches = |name: &str| -> Result<bool, AppError> {
        let paths = state
            .local_mods
            .iter()
            .flat_map(|item| &item.files)
            .chain(
                state
                    .packages
                    .iter()
                    .filter(|pkg| pkg.enabled)
                    .flat_map(|pkg| &pkg.files),
            )
            .map(String::as_str);
        let Some(path) = plugin(paths, name) else {
            return Ok(false);
        };
        let Some(expected) = local.plugin_digest(name) else {
            return Ok(false);
        };
        Ok(expected == fingerprint(&checked_file(runtime, path)?)?)
    };
    let translator = matches(TRANSLATOR)?;
    let boombox = matches(BOOMBOX)?;
    if !translator && !boombox {
        return Ok(Vec::new());
    }
    // Unlike a share import, explicit repair can also complete a partial playlist.
    let support = Support {
        translator,
        boombox,
        translation_data: translator,
        songs: boombox,
    };
    Ok(support
        .candidates(local)
        .filter(|path| {
            fs::symlink_metadata(runtime.join(path))
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        })
        .cloned()
        .collect())
}

impl Store {
    pub fn preview_profile_repair(
        &self,
        id: Uuid,
        local: &LocalImportPlan,
    ) -> Result<Vec<String>, AppError> {
        let _lock = self.snapshot_lock()?;
        self.profile_file(id)?;
        let runtime = self.runtime(id);
        transaction::recover(&runtime)?;
        missing(&runtime, local, &transaction::state(&runtime)?)
    }

    pub fn repair_profile(
        &self,
        id: Uuid,
        local: &LocalImportPlan,
        expected: &[String],
        task: &TaskCtx,
    ) -> Result<(), AppError> {
        let _lock = self.lock()?;
        deployment::ensure_stopped()?;
        task.check_cancelled()?;
        self.profile_file(id)?;
        let runtime = self.runtime(id);
        transaction::recover(&runtime)?;
        let state = transaction::state(&runtime)?;
        let files = missing(&runtime, local, &state)?;
        if files.is_empty() || files != expected {
            return Err(AppError::LocalImportChanged);
        }
        self.clean_staging()?;
        transaction::supplement(&self.root, &runtime, local, &files, task)
    }
}
