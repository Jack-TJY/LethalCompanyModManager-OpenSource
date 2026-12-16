mod cfg;
mod metadata;

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use crate::{
    resolve::Version,
    transaction::{InstalledPackage, RuntimeState},
};

use super::*;
pub use cfg::FieldKey;

const MAX_DLL: usize = 32 * 1024 * 1024;
const INVALID_VALUE: AppError = AppError::ModSettingInvalidValue;
const INVALID_PRESET: AppError = AppError::ModSettingPresetInvalid;
const PRESET_MISMATCH: AppError = AppError::ModSettingPresetMismatch;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModTarget {
    namespace: String,
    name: String,
    version: String,
    local_path: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormTarget {
    item: ModTarget,
    file: String,
    revision: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModForm {
    files: Vec<FormFile>,
    unsupported: Vec<String>,
    may_generate: bool,
    can_exchange: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingAvailability {
    Editable,
    MayGenerate,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FormFile {
    name: String,
    revision: String,
    read_only: bool,
    fields: Vec<cfg::Field>,
}

#[derive(Deserialize)]
pub struct FieldEdit {
    #[serde(flatten)]
    id: FieldKey,
    value: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Preset {
    schema: u32,
    package: Version,
    file: String,
    fields: Vec<PresetField>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct PresetField {
    #[serde(flatten)]
    id: FieldKey,
    type_name: String,
    value: String,
}

struct OpenFormFile {
    version: Option<Version>,
    path: PathBuf,
    setting: ModSetting,
    fields: Vec<cfg::Field>,
}

struct FormContext {
    index: FormIndex,
    directory: Option<PathBuf>,
    owner: usize,
    version: Option<Version>,
}

#[derive(Debug, Serialize)]
pub struct PresetDiff {
    #[serde(flatten)]
    id: FieldKey,
    current: Option<String>,
    value: String,
    issue: Option<PresetIssue>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum PresetIssue {
    Missing,
    TypeChanged,
    InvalidValue,
    Unchanged,
}

impl Store {
    pub fn scan_mod_settings(
        &self,
        id: Uuid,
    ) -> Result<BTreeMap<String, SettingAvailability>, AppError> {
        let runtime = self.runtime(id);
        let (directory, state) = {
            let _lock = self.snapshot_lock()?;
            let directory = self.mod_settings_directory(id)?;
            (directory, transaction::state(&runtime)?)
        };
        let index = FormIndex::new(&runtime, &state);
        let found = index.availability(directory.as_deref())?;
        let owners = state
            .packages
            .iter()
            .enumerate()
            .filter(|(_, package)| !package.version.is_loader())
            .map(|(owner, package)| (owner, format!("package:{}", package.version.key())))
            .chain(
                state
                    .local_mods
                    .iter()
                    .enumerate()
                    .filter_map(|(position, item)| {
                        item.files
                            .first()
                            .map(|path| (state.packages.len() + position, format!("local:{path}")))
                    }),
            );
        let _lock = self.snapshot_lock()?;
        self.mod_settings_directory(id)?;
        if state.baseline != transaction::state(&runtime)?.baseline {
            return Err(AppError::InstallPlanChanged);
        }
        Ok(owners
            .filter_map(|(owner, key)| found.get(&owner).map(|value| (key, *value)))
            .collect())
    }

    pub fn mod_form(&self, id: Uuid, target: &ModTarget) -> Result<ModForm, AppError> {
        let _lock = self.lock()?;
        let FormContext {
            index,
            directory,
            owner,
            version,
        } = self.form_context(id, target)?;
        let mut form = ModForm {
            files: Vec::new(),
            unsupported: Vec::new(),
            may_generate: false,
            can_exchange: version.is_some(),
        };
        index.visit_files(directory.as_deref(), Some(owner), |_, file| {
            if file.fields.is_empty() {
                form.unsupported.push(file.name);
            } else {
                form.files.push(file);
            }
        })?;
        form.may_generate =
            form.files.is_empty() && form.unsupported.is_empty() && index.may_generate(owner);
        form.files.sort_by(|left, right| left.name.cmp(&right.name));
        form.unsupported.sort();
        Ok(form)
    }

    pub fn save_mod_form(
        &self,
        id: Uuid,
        target: &FormTarget,
        changes: &[FieldEdit],
    ) -> Result<FormFile, AppError> {
        let _lock = self.lock()?;
        deployment::ensure_stopped()?;
        let OpenFormFile {
            path,
            setting,
            fields,
            ..
        } = self.form_file(id, target)?;
        if setting.read_only {
            return Err(AppError::ModSettingReadOnly);
        }
        let mut text = setting.text;
        let revision = if apply_fields(&mut text, &fields, changes)? {
            self.write_setting(
                id,
                &target.file,
                &setting.revision,
                &text,
                &path,
                deployment::ensure_stopped,
            )?
        } else {
            setting.revision
        };
        Ok(FormFile {
            name: target.file.clone(),
            revision,
            read_only: false,
            fields: cfg::fields(&text),
        })
    }

    pub fn make_mod_preset(
        &self,
        id: Uuid,
        target: &FormTarget,
        selected: &[FieldKey],
    ) -> Result<Vec<u8>, AppError> {
        let _lock = self.lock()?;
        let OpenFormFile {
            version, fields, ..
        } = self.form_file(id, target)?;
        let package = version.ok_or(PRESET_MISMATCH)?;
        let wanted: BTreeSet<_> = selected.iter().collect();
        let fields: Vec<_> = fields
            .into_iter()
            .filter(|field| wanted.contains(&field.id) && field.accepts(&field.value))
            .map(|field| PresetField {
                id: field.id,
                type_name: field.type_name,
                value: field.value,
            })
            .collect();
        if fields.is_empty() || fields.len() != selected.len() {
            return Err(INVALID_PRESET);
        }
        let bytes = serde_json::to_vec_pretty(&Preset {
            schema: 1,
            package,
            file: target.file.clone(),
            fields,
        })
        .map_err(|_| INVALID_PRESET)?;
        if bytes.len() > MAX_EDITOR_BYTES {
            return Err(AppError::ModSettingTooLarge);
        }
        Ok(bytes)
    }

    pub fn preview_mod_preset(
        &self,
        id: Uuid,
        target: &FormTarget,
        path: &Path,
    ) -> Result<Vec<PresetDiff>, AppError> {
        let (bytes, _) = read_regular(path, MAX_EDITOR_BYTES)?;
        self.preview_mod_preset_bytes(id, target, &bytes)
    }

    fn preview_mod_preset_bytes(
        &self,
        id: Uuid,
        target: &FormTarget,
        bytes: &[u8],
    ) -> Result<Vec<PresetDiff>, AppError> {
        let preset: Preset = serde_json::from_slice(bytes).map_err(|_| INVALID_PRESET)?;
        if preset.schema != 1
            || preset.fields.is_empty()
            || !preset.package.valid()
            || !valid_setting(&preset.file)
        {
            return Err(INVALID_PRESET);
        }
        let _lock = self.lock()?;
        let OpenFormFile {
            version, fields, ..
        } = self.form_file(id, target)?;
        if !preset.file.eq_ignore_ascii_case(&target.file)
            || !version.is_some_and(|version| {
                version.key() == preset.package.key() && version.version == preset.package.version
            })
        {
            return Err(PRESET_MISMATCH);
        }
        let mut used = BTreeSet::new();
        if preset.fields.iter().any(|entry| !used.insert(&entry.id)) {
            return Err(INVALID_PRESET);
        }
        let by_id: BTreeMap<_, _> = fields.iter().map(|field| (&field.id, field)).collect();
        Ok(preset
            .fields
            .into_iter()
            .map(|entry| {
                let field = by_id.get(&entry.id);
                let issue = match field {
                    None => Some(PresetIssue::Missing),
                    Some(field) if field.type_name != entry.type_name => {
                        Some(PresetIssue::TypeChanged)
                    }
                    Some(field) if !field.accepts(&entry.value) => Some(PresetIssue::InvalidValue),
                    Some(field) if field.value == entry.value => Some(PresetIssue::Unchanged),
                    Some(_) => None,
                };
                PresetDiff {
                    id: entry.id,
                    current: field.map(|field| field.value.clone()),
                    value: entry.value,
                    issue,
                }
            })
            .collect())
    }

    fn form_file(&self, id: Uuid, target: &FormTarget) -> Result<OpenFormFile, AppError> {
        if !extension_is(&target.file, "cfg") {
            return Err(UNAVAILABLE);
        }
        let FormContext {
            index,
            owner,
            version,
            ..
        } = self.form_context(id, &target.item)?;
        let path = self.mod_setting_path(id, &target.file)?;
        let setting = read_text(&path)?;
        if index.owner_of(&target.file, &setting.text) != Some(owner) {
            return Err(UNAVAILABLE);
        }
        if setting.revision != target.revision {
            return Err(AppError::ModSettingChanged);
        }
        let fields = cfg::fields(&setting.text);
        Ok(OpenFormFile {
            version,
            path,
            setting,
            fields,
        })
    }

    fn form_context(&self, id: Uuid, target: &ModTarget) -> Result<FormContext, AppError> {
        let directory = self.mod_settings_directory(id)?;
        let runtime = self.runtime(id);
        let mut state = transaction::state(&runtime)?;
        if target.local_path.is_some() {
            crate::local_import::recognize_existing(&runtime, &mut state.local_mods);
        }
        let (owner, version) = find_target(&state, target)?;
        Ok(FormContext {
            index: FormIndex::new(&runtime, &state),
            directory,
            owner,
            version,
        })
    }
}

fn apply_fields(
    text: &mut String,
    fields: &[cfg::Field],
    changes: &[FieldEdit],
) -> Result<bool, AppError> {
    let mut used = BTreeSet::new();
    let by_id: BTreeMap<_, _> = fields.iter().map(|field| (&field.id, field)).collect();
    let mut edits = Vec::new();
    for edit in changes {
        let field = by_id.get(&edit.id).ok_or(INVALID_VALUE)?;
        if !used.insert(&edit.id) || !field.accepts(&edit.value) {
            return Err(INVALID_VALUE);
        }
        if field.value != edit.value {
            edits.push((field.location.clone(), &edit.value));
        }
    }
    edits.sort_unstable_by_key(|(range, _)| std::cmp::Reverse(range.start));
    for (range, value) in &edits {
        text.replace_range(range.clone(), value);
    }
    Ok(!edits.is_empty())
}

type Claims = BTreeMap<String, Option<usize>>;

struct FormIndex {
    declared: Claims,
    guids: Claims,
    config_users: BTreeSet<usize>,
}

impl FormIndex {
    fn new(runtime: &Path, state: &RuntimeState) -> Self {
        let mut index = Self {
            declared: BTreeMap::new(),
            guids: BTreeMap::new(),
            config_users: BTreeSet::new(),
        };
        for (position, package) in state.packages.iter().enumerate() {
            for file in &package.files {
                index.register_file(runtime, position, file, Some(package));
            }
        }
        for (position, item) in state.local_mods.iter().enumerate() {
            if !item
                .files
                .iter()
                .any(|file| !file.starts_with("BepInEx/config/"))
            {
                continue;
            }
            for file in &item.files {
                index.register_file(runtime, state.packages.len() + position, file, None);
            }
        }
        index
    }

    fn may_generate(&self, owner: usize) -> bool {
        self.config_users.contains(&owner) && self.guids.values().any(|claim| *claim == Some(owner))
    }

    fn availability(
        &self,
        directory: Option<&Path>,
    ) -> Result<BTreeMap<usize, SettingAvailability>, AppError> {
        let mut found = BTreeMap::new();
        let mut has_file = BTreeSet::new();
        self.visit_files(directory, None, |owner, file| {
            has_file.insert(owner);
            if !file.fields.is_empty() {
                found.insert(owner, SettingAvailability::Editable);
            }
        })?;
        for &owner in &self.config_users {
            if !has_file.contains(&owner) && self.may_generate(owner) {
                found.insert(owner, SettingAvailability::MayGenerate);
            }
        }
        Ok(found)
    }

    fn visit_files(
        &self,
        directory: Option<&Path>,
        filter: Option<usize>,
        mut visit: impl FnMut(usize, FormFile),
    ) -> Result<(), AppError> {
        let Some(directory) = directory else {
            return Ok(());
        };
        let runtime = directory
            .parent()
            .and_then(Path::parent)
            .ok_or(DATA_ERROR)?;
        let Some(directory) = config_directory(runtime)? else {
            return Ok(());
        };
        for entry in fs::read_dir(directory).map_err(|_| DATA_ERROR)? {
            let entry = entry.map_err(|_| DATA_ERROR)?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !valid_setting(&name) {
                continue;
            }
            let setting = match read_text(&entry.path()) {
                Ok(setting) => Some(setting),
                Err(AppError::ModSettingTooLarge | AppError::ModSettingInvalidText) => None,
                Err(_) => continue,
            };
            let Some(owner) = self
                .owner_of(&name, setting.as_ref().map_or("", |setting| &setting.text))
                .filter(|owner| filter.is_none_or(|filter| filter == *owner))
            else {
                continue;
            };
            let fields = match &setting {
                Some(setting) if extension_is(&name, "cfg") => cfg::fields(&setting.text),
                _ => Vec::new(),
            };
            let read_only = setting.as_ref().is_none_or(|setting| setting.read_only);
            visit(
                owner,
                FormFile {
                    name,
                    revision: setting.map_or_else(String::new, |setting| setting.revision),
                    read_only,
                    fields,
                },
            );
        }
        Ok(())
    }

    fn register_file(
        &mut self,
        runtime: &Path,
        owner: usize,
        file: &str,
        package: Option<&InstalledPackage>,
    ) {
        if let Some(name) = file
            .strip_prefix("BepInEx/config/")
            .filter(|name| valid_setting(name))
        {
            claim(&mut self.declared, name.to_ascii_lowercase(), owner);
        } else if extension_is(file, "dll")
            && (file.starts_with("BepInEx/plugins/") || file.starts_with("BepInEx/patchers/"))
        {
            let path = package.map_or_else(
                || file.to_owned(),
                |package| transaction::storage_path(package, file),
            );
            let relative = Path::new(&path);
            if !relative.ancestors().skip(1).all(|parent| {
                profile_delete::require_directory(&runtime.join(parent), UNAVAILABLE).is_ok()
            }) {
                return;
            }
            if let Ok((bytes, _)) = read_regular(&runtime.join(relative), MAX_DLL)
                && let Some(plugins) = metadata::plugins(&bytes)
            {
                if plugins.uses_config {
                    self.config_users.insert(owner);
                }
                for guid in plugins.guids {
                    claim(&mut self.guids, guid, owner);
                }
            }
        }
    }

    fn owner_of(&self, name: &str, text: &str) -> Option<usize> {
        let stem = extension_is(name, "cfg")
            .then(|| name.rsplit_once('.').unwrap().0.to_ascii_lowercase());
        let from_name = stem.as_ref().and_then(|name| self.guids.get(name));
        let header = if stem.is_some() {
            guid_header(text).ok()?
        } else {
            None
        };
        let from_header = header.as_ref().and_then(|guid| self.guids.get(guid));
        if let Some(header) = &header
            && (from_header.is_none() || (from_name.is_some() && stem.as_ref() != Some(header)))
        {
            return None;
        }
        let declared = self.declared.get(&name.to_ascii_lowercase());
        let mut claims = [declared, from_name, from_header].into_iter().flatten();
        let owner = (*claims.next()?)?;
        claims.all(|claim| *claim == Some(owner)).then_some(owner)
    }
}

fn find_target(
    state: &RuntimeState,
    target: &ModTarget,
) -> Result<(usize, Option<Version>), AppError> {
    if let Some(path) = &target.local_path {
        let (position, item) = state
            .local_mods
            .iter()
            .enumerate()
            .find(|(_, item)| {
                item.files.first() == Some(path)
                    && item
                        .files
                        .iter()
                        .any(|file| !file.starts_with("BepInEx/config/"))
            })
            .ok_or(AppError::PackageNotInstalled)?;
        let matches = match &item.verified {
            Some(version) => matches_target(version, target),
            None => {
                target.namespace == "本地模组"
                    && target.name == item.name
                    && target.version.is_empty()
            }
        };
        if matches {
            return Ok((state.packages.len() + position, item.verified.clone()));
        }
    } else if let Some((position, item)) = state
        .packages
        .iter()
        .enumerate()
        .find(|(_, item)| !item.version.is_loader() && matches_target(&item.version, target))
    {
        return Ok((position, Some(item.version.clone())));
    }
    Err(AppError::PackageNotInstalled)
}

fn matches_target(version: &Version, target: &ModTarget) -> bool {
    version.namespace.eq_ignore_ascii_case(&target.namespace)
        && version.name.eq_ignore_ascii_case(&target.name)
        && version.version == target.version
}

fn claim(claims: &mut Claims, key: String, owner: usize) {
    claims
        .entry(key)
        .and_modify(|value| *value = None)
        .or_insert(Some(owner));
}

fn guid_header(text: &str) -> Result<Option<String>, ()> {
    let mut header = None;
    for line in text
        .trim_start_matches('\u{feff}')
        .split(['\r', '\n'])
        .map(str::trim)
    {
        if !line.starts_with('#') && !line.is_empty() {
            break;
        }
        if let Some(value) = line.strip_prefix("## Plugin GUID:").map(str::trim) {
            if header.is_some() || !metadata::valid_guid(value) {
                return Err(());
            }
            header = Some(value.to_ascii_lowercase());
        }
    }
    Ok(header)
}

#[cfg(test)]
mod tests;
