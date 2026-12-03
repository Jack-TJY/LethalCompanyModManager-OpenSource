use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};

use lcmm_common::AppError;
use serde::{Deserialize, Serialize};

pub fn data_directory() -> io::Result<PathBuf> {
    let executable = std::env::current_exe()?;
    let directory = executable
        .parent()
        .ok_or_else(|| io::Error::other("executable has no parent"))?
        .join("data");
    fs::create_dir_all(&directory)?;
    let metadata = fs::symlink_metadata(&directory)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::other("data directory is a reparse point"));
        }
    }
    if metadata.is_symlink() {
        return Err(io::Error::other("data directory is a symbolic link"));
    }
    let mut probe = tempfile::NamedTempFile::new_in(&directory)?;
    probe.write_all(b"data")?;
    probe.close()?;
    Ok(directory)
}

pub fn legacy_directory() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .map(|path| path.join("LethalCompanyModManager"))
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    game_directory: Option<PathBuf>,
}

#[derive(Clone)]
pub struct SettingsFile(PathBuf);

impl SettingsFile {
    pub fn new(data: &Path) -> Self {
        Self(data.join("settings.json"))
    }

    pub fn game_directory(&self) -> Result<Option<PathBuf>, AppError> {
        match File::open(&self.0) {
            Ok(file) => serde_json::from_reader::<_, Settings>(file)
                .map(|settings| settings.game_directory)
                .map_err(|_| AppError::DataUnavailable),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(AppError::DataUnavailable),
        }
    }

    pub fn remember_game_directory(&self, directory: PathBuf) -> Result<(), AppError> {
        let write = || -> io::Result<()> {
            let parent = self
                .0
                .parent()
                .ok_or_else(|| io::Error::other("settings file has no parent"))?;
            let mut temp = tempfile::NamedTempFile::new_in(parent)?;
            let settings = Settings {
                game_directory: Some(directory),
            };
            serde_json::to_writer_pretty(&mut temp, &settings).map_err(io::Error::other)?;
            temp.write_all(b"\n")?;
            temp.as_file().sync_all()?;
            temp.persist(&self.0)?;
            Ok(())
        };
        write().map_err(|_| AppError::DataUnavailable)
    }
}

pub fn check_webview() -> bool {
    #[cfg(windows)]
    if tauri::webview_version().is_err() {
        use std::ptr::null;
        use windows_sys::Win32::UI::{
            Shell::ShellExecuteW,
            WindowsAndMessaging::{IDYES, MB_ICONWARNING, MB_YESNO, SW_SHOWNORMAL},
        };

        let message = "未找到 Microsoft Edge WebView2 Runtime。请从微软安装 Evergreen Runtime，然后重新运行管理器。\n\n是否打开微软官方下载页？";
        if message_box(message, MB_ICONWARNING | MB_YESNO) == IDYES {
            let url =
                wide("https://developer.microsoft.com/microsoft-edge/webview2/#download-section");
            // All arguments remain live and the URI is a fixed Microsoft HTTPS link.
            unsafe {
                ShellExecuteW(
                    std::ptr::null_mut(),
                    null(),
                    url.as_ptr(),
                    null(),
                    null(),
                    SW_SHOWNORMAL,
                );
            }
        }
        return false;
    }
    true
}

pub fn startup_error(message: &str) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK};
        message_box(message, MB_ICONERROR | MB_OK);
    }
    #[cfg(not(windows))]
    eprintln!("{message}");
}

#[cfg(windows)]
fn message_box(message: &str, flags: u32) -> i32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_SETFOREGROUND, MessageBoxW};

    let message = wide(message);
    let title = wide("致命公司模组管理器");
    // Both strings are NUL-terminated and live for the synchronous call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            flags | MB_SETFOREGROUND,
        )
    }
}

#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}
