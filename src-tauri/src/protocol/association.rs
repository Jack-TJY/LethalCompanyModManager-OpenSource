use std::{
    ffi::{OsStr, OsString},
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::Path,
    ptr::null,
};

use windows_sys::Win32::UI::Shell::{
    ASSOCF_IS_PROTOCOL, ASSOCSTR, ASSOCSTR_COMMAND, ASSOCSTR_EXECUTABLE, ASSOCSTR_FRIENDLYAPPNAME,
    AssocQueryStringW, SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify,
};
use winreg::{
    RegKey,
    enums::{HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, RegDisposition},
    transaction::Transaction,
};

use super::{LINK_ARGUMENT, ProtocolStatus};

const SCHEME: &str = "ror2mm";
const CLASSES: &str = r"Software\Classes";
const COMMAND: &str = r"shell\open\command";
const OWNER: &str = "LethalCompanyModManagerOwner";
const PRODUCT: &str = "io.github.jack-tjy.lethal-company-mod-manager";
const TITLE: &str = "URL:Lethal Company Mod Manager";
const USER_CHOICE: &str =
    r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\ror2mm\UserChoice";

pub(super) fn status(change: Option<bool>) -> io::Result<ProtocolStatus> {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let classes = user.open_subkey(CLASSES)?;
    let command = command_for(&std::env::current_exe()?);
    let (current, owned) = read_status(&user, &classes, &command)?;
    let desired = match change {
        Some(true) if matches!(current.state, "off" | "moved") => Some(command.as_os_str()),
        Some(false) if current.can_disable => None,
        _ => return Ok(current),
    };
    let transaction = Transaction::new()?;
    if update(&classes, &transaction, owned.as_deref(), desired)? {
        transaction.commit()?;
        notify_shell();
    } else {
        transaction.rollback()?;
    }
    read_status(&user, &classes, &command).map(|(status, _)| status)
}

fn update(
    classes: &RegKey,
    tx: &Transaction,
    previous: Option<&OsStr>,
    desired: Option<&OsStr>,
) -> io::Result<bool> {
    if let (None, Some(command)) = (previous, desired) {
        let (key, disposition) = classes.create_subkey_transacted(SCHEME, tx)?;
        if disposition != RegDisposition::REG_CREATED_NEW_KEY {
            return Ok(false);
        }
        key.set_value("", &TITLE)?;
        key.set_value("URL Protocol", &"")?;
        key.set_value(OWNER, &PRODUCT)?;
        key.create_subkey_transacted(COMMAND, tx)?
            .0
            .set_value("", &command)?;
        return Ok(true);
    }
    let key = classes.open_subkey_transacted(SCHEME, tx)?;
    if previous.is_none() || owned_command(&key, Some(tx)).as_deref() != previous {
        return Ok(false);
    }
    if let Some(command) = desired {
        key.open_subkey_transacted_with_flags(COMMAND, tx, KEY_SET_VALUE)?
            .set_value("", &command)?;
    } else {
        // Only remove the exact tree we created. Never recursively delete a handler.
        for path in [COMMAND, r"shell\open", "shell"] {
            key.delete_subkey_transacted(path, tx)?;
        }
        drop(key);
        classes.delete_subkey_transacted(SCHEME, tx)?;
    }
    Ok(true)
}

fn owned_command(key: &RegKey, tx: Option<&Transaction>) -> Option<OsString> {
    let root = key.query_info().ok()?;
    if (root.values, root.sub_keys) != (3, 1)
        || key.get_value::<String, _>(OWNER).ok()? != PRODUCT
        || key.get_value::<String, _>("").ok()? != TITLE
        || !key.get_value::<String, _>("URL Protocol").ok()?.is_empty()
    {
        return None;
    }
    for (path, expected) in [
        ("shell", (0, 1)),
        (r"shell\open", (0, 1)),
        (COMMAND, (1, 0)),
    ] {
        let child = match tx {
            Some(tx) => key.open_subkey_transacted(path, tx),
            None => key.open_subkey(path),
        }
        .ok()?;
        let meta = child.query_info().ok()?;
        if (meta.values, meta.sub_keys) != expected {
            return None;
        }
        if path == COMMAND {
            let command = child.get_value::<OsString, _>("").ok()?;
            return is_our_command(&command).then_some(command);
        }
    }
    None
}

fn read_status(
    user: &RegKey,
    classes: &RegKey,
    desired: &OsStr,
) -> io::Result<(ProtocolStatus, Option<OsString>)> {
    let local = open(classes, SCHEME)?;
    let choice = open(user, USER_CHOICE)?;
    let global = open(&RegKey::predef(HKEY_CLASSES_ROOT), SCHEME)?;
    let owned = local.as_ref().and_then(|key| owned_command(key, None));
    let effective = association(ASSOCSTR_COMMAND);
    let state = if let Some(own) = owned.as_ref().filter(|own| {
        effective.as_deref() == Some(own.as_os_str()) || (effective.is_none() && choice.is_none())
    }) {
        if own == desired { "active" } else { "moved" }
    } else if local.is_some() || global.is_some() || choice.is_some() || effective.is_some() {
        "other"
    } else {
        "off"
    };
    let handler = (state == "other")
        .then(|| {
            association(ASSOCSTR_FRIENDLYAPPNAME)
                .or_else(|| {
                    let exe = association(ASSOCSTR_EXECUTABLE)?;
                    Path::new(&exe).file_name().map(OsStr::to_owned)
                })
                .map(|label| label.to_string_lossy().into_owned())
        })
        .flatten();
    Ok((
        ProtocolStatus {
            state,
            handler,
            can_disable: owned.is_some(),
        },
        owned,
    ))
}

fn open(base: &RegKey, path: &str) -> io::Result<Option<RegKey>> {
    match base.open_subkey_with_flags(path, KEY_READ) {
        Ok(key) => Ok(Some(key)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn command_for(exe: &Path) -> OsString {
    let mut command = OsString::from("\"");
    command.push(exe);
    command.push(format!("\" {LINK_ARGUMENT} \"%1\""));
    command
}

fn is_our_command(command: &OsStr) -> bool {
    let command = command.to_string_lossy();
    let ending = format!("\" {LINK_ARGUMENT} \"%1\"");
    command
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix(&ending))
        .is_some_and(|exe| Path::new(exe).is_absolute() && !exe.contains('"'))
}

fn association(kind: ASSOCSTR) -> Option<OsString> {
    let scheme: Vec<_> = OsStr::new(SCHEME).encode_wide().chain([0]).collect();
    let mut output = vec![0; 32_768];
    let mut size = output.len() as u32;
    // The scheme is NUL terminated and `size` is the capacity of the writable buffer.
    let result = unsafe {
        AssocQueryStringW(
            ASSOCF_IS_PROTOCOL,
            kind,
            scheme.as_ptr(),
            null(),
            output.as_mut_ptr(),
            &mut size,
        )
    };
    if result != 0 {
        return None;
    }
    let end = output.iter().position(|&value| value == 0)?;
    (end > 0).then(|| OsString::from_wide(&output[..end]))
}

fn notify_shell() {
    // This association-change notification takes no item pointers.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, null(), null()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    // All writes are confined to an uncommitted, random test key outside Software\Classes.
    fn isolated(test: impl FnOnce(&RegKey, &Transaction) -> io::Result<()>) -> io::Result<()> {
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let path = format!(r"Software\LCMM-Test-{}", uuid::Uuid::new_v4());
        let tx = Transaction::new()?;
        let (root, disposition) = user.create_subkey_transacted(&path, &tx)?;
        assert_eq!(disposition, RegDisposition::REG_CREATED_NEW_KEY);
        test(&root, &tx)?;
        drop(root);
        tx.rollback()?;
        assert!(open(&user, &path)?.is_none());
        Ok(())
    }

    #[test]
    fn create_move_and_remove_owned_protocol() -> io::Result<()> {
        isolated(|root, tx| {
            let first = command_for(Path::new(r"X:\示例 1\manager.exe"));
            let second = command_for(Path::new(r"X:\示例 2\manager.exe"));
            assert!(update(root, tx, None, Some(&first))?);
            assert_eq!(
                owned_command(&root.open_subkey_transacted(SCHEME, tx)?, Some(tx)),
                Some(first.clone())
            );
            assert!(update(root, tx, Some(&first), Some(&second))?);
            assert!(!update(root, tx, Some(&first), None)?);
            assert!(update(root, tx, Some(&second), None)?);
            assert!(root.open_subkey_transacted(SCHEME, tx).is_err());
            Ok(())
        })
    }

    #[test]
    fn preserves_existing_handlers_and_foreign_additions() -> io::Result<()> {
        isolated(|root, tx| {
            let command = command_for(Path::new(r"X:\Example\manager.exe"));
            assert!(update(root, tx, None, Some(&command))?);
            let key =
                root.open_subkey_transacted_with_flags(SCHEME, tx, KEY_READ | KEY_SET_VALUE)?;
            key.set_value("Foreign", &"preserve")?;
            assert!(!update(root, tx, Some(&command), None)?);
            assert!(!update(root, tx, None, Some(&command))?);
            assert_eq!(key.get_value::<String, _>("Foreign")?, "preserve");
            assert!(owned_command(&key, Some(tx)).is_none());
            Ok(())
        })
    }
}
