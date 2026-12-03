use lcmm_common::AppError;
use serde::{Deserialize, Serialize};
use tauri::WebviewWindow;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Appearance {
    dark: bool,
    glass: bool,
    native_caption: bool,
    system_backdrop: bool,
}

#[tauri::command]
pub async fn window_appearance(window: WebviewWindow) -> Result<Appearance, AppError> {
    #[cfg(windows)]
    {
        windows::appearance(&window)
    }

    #[cfg(not(windows))]
    {
        Ok(Appearance {
            dark: matches!(window.theme(), Ok(tauri::Theme::Dark)),
            glass: true,
            native_caption: true,
            system_backdrop: false,
        })
    }
}

#[tauri::command]
pub async fn window_system_menu(window: WebviewWindow, at_cursor: bool) -> Result<(), AppError> {
    #[cfg(windows)]
    windows::show_menu(&window, at_cursor)?;
    #[cfg(not(windows))]
    let _ = (window, at_cursor);
    Ok(())
}

#[derive(Deserialize)]
pub enum DragRegion {
    Caption,
    North,
    NorthEast,
    East,
    SouthEast,
    South,
    SouthWest,
    West,
    NorthWest,
}

#[tauri::command]
pub async fn window_start_drag(window: WebviewWindow, region: DragRegion) -> Result<(), AppError> {
    #[cfg(windows)]
    windows::start_drag(&window, region)?;
    #[cfg(not(windows))]
    let _ = (window, region);
    Ok(())
}

#[cfg(windows)]
mod windows {
    use std::{ffi::c_void, mem::size_of, ptr};

    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{
            Dwm::{
                DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR,
                DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_TEXT_COLOR, DwmSetWindowAttribute,
            },
            Gdi::ScreenToClient,
        },
        System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::ReleaseCapture,
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{
                EnableMenuItem, GetClientRect, GetCursorPos, GetSystemMenu, GetWindowRect,
                HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP,
                HTTOPLEFT, HTTOPRIGHT, IsZoomed, MF_BYCOMMAND, MF_ENABLED, MF_GRAYED, PostMessageW,
                SC_MAXIMIZE, SC_MOVE, SC_RESTORE, SC_SIZE, SPI_GETHIGHCONTRAST,
                SystemParametersInfoW, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
                WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDOWN, WM_NCRBUTTONUP, WM_SYSCOMMAND,
            },
        },
    };

    use super::*;

    const DARK_CAPTION: u32 = 0x001c_1c1c;
    const LIGHT_CAPTION: u32 = 0x00f3_f3f3;
    const SYSTEM_COLOR: u32 = 0xffff_ffff;
    const CAPTION_HOOK: usize = 1;

    pub(super) fn appearance(window: &WebviewWindow) -> Result<Appearance, AppError> {
        let hwnd = hwnd(window)?;
        let dark = preference("AppsUseLightTheme").map_or_else(
            || matches!(window.theme(), Ok(tauri::Theme::Dark)),
            |value| value == 0,
        );
        let high_contrast = high_contrast();
        let glass = !high_contrast && preference("EnableTransparency").unwrap_or(1) != 0;
        let color: u32 = if high_contrast {
            SYSTEM_COLOR
        } else if dark {
            DARK_CAPTION
        } else {
            LIGHT_CAPTION
        };
        // Windows 11 can recolor the native caption and retain its Snap Layout buttons.
        let native_caption = attribute(hwnd, DWMWA_CAPTION_COLOR, &color) || high_contrast;
        if native_caption {
            let foreground: u32 = if high_contrast {
                SYSTEM_COLOR
            } else if dark {
                LIGHT_CAPTION
            } else {
                DARK_CAPTION
            };
            attribute(hwnd, DWMWA_TEXT_COLOR, &foreground);
            attribute(hwnd, DWMWA_BORDER_COLOR, &color);
        }
        if window.is_decorated().ok() != Some(native_caption) {
            window
                .set_decorations(native_caption)
                .map_err(|_| AppError::OperationFailed)?;
        }
        update_caption_hit_test(window, native_caption)?;
        let backdrop = if glass && native_caption {
            DWMSBT_MAINWINDOW
        } else {
            DWMSBT_NONE
        };
        let supported = attribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &backdrop);
        Ok(Appearance {
            dark,
            glass,
            native_caption,
            system_backdrop: supported && backdrop == DWMSBT_MAINWINDOW,
        })
    }

    fn update_caption_hit_test(
        window: &WebviewWindow,
        native_caption: bool,
    ) -> Result<(), AppError> {
        let target = window.clone();
        window
            .run_on_main_thread(move || {
                let Ok(hwnd) = hwnd(&target) else {
                    return;
                };
                unsafe {
                    if native_caption {
                        RemoveWindowSubclass(hwnd, Some(caption_proc), CAPTION_HOOK);
                    } else {
                        SetWindowSubclass(hwnd, Some(caption_proc), CAPTION_HOOK, 0);
                    }
                }
            })
            .map_err(|_| AppError::OperationFailed)
    }

    unsafe extern "system" fn caption_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        id: usize,
        _: usize,
    ) -> LRESULT {
        unsafe {
            if message == WM_NCDESTROY {
                RemoveWindowSubclass(hwnd, Some(caption_proc), id);
            } else if message == WM_NCRBUTTONUP && wparam == HTCAPTION as usize {
                display_menu(hwnd, true);
                return 0;
            }
            let hit = DefSubclassProc(hwnd, message, wparam, lparam);
            if message != WM_NCHITTEST || hit != HTCLIENT as LRESULT {
                return hit;
            }
            let mut point = POINT {
                x: i32::from(lparam as i16),
                y: i32::from((lparam >> 16) as i16),
            };
            let mut bounds = RECT::default();
            if ScreenToClient(hwnd, &mut point) == 0 || GetClientRect(hwnd, &mut bounds) == 0 {
                return hit;
            }
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            // Reserve the renderer's three 46 px caption buttons and the top resize edge.
            if point.x >= 0
                && point.x < bounds.right - (3 * 46 * dpi / 96)
                && point.y >= 6 * dpi / 96
                && point.y < 44 * dpi / 96
            {
                HTCAPTION as LRESULT
            } else {
                hit
            }
        }
    }

    pub(super) fn show_menu(window: &WebviewWindow, at_cursor: bool) -> Result<(), AppError> {
        let target = window.clone();
        window
            .run_on_main_thread(move || {
                let Ok(hwnd) = hwnd(&target) else {
                    return;
                };
                unsafe { display_menu(hwnd, at_cursor) };
            })
            .map_err(|_| AppError::OperationFailed)
    }

    // Called by the caption procedure or dispatched to the native window thread.
    unsafe fn display_menu(hwnd: HWND, at_cursor: bool) {
        unsafe {
            let menu = GetSystemMenu(hwnd, 0);
            if menu.is_null() {
                return;
            }
            let mut point = POINT::default();
            if at_cursor {
                if GetCursorPos(&mut point) == 0 {
                    return;
                }
            } else {
                let mut bounds = RECT::default();
                if GetWindowRect(hwnd, &mut bounds) == 0 {
                    return;
                }
                point = POINT {
                    x: bounds.left + 12,
                    y: bounds.top + 38,
                };
            }
            let maximized = IsZoomed(hwnd) != 0;
            for (command, enabled) in [
                (SC_RESTORE, maximized),
                (SC_MOVE, !maximized),
                (SC_SIZE, !maximized),
                (SC_MAXIMIZE, !maximized),
            ] {
                EnableMenuItem(
                    menu,
                    command,
                    MF_BYCOMMAND | if enabled { MF_ENABLED } else { MF_GRAYED },
                );
            }
            let command = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                0,
                hwnd,
                ptr::null(),
            );
            if command != 0 {
                PostMessageW(hwnd, WM_SYSCOMMAND, command as usize, 0);
            }
        }
    }

    fn hwnd(window: &WebviewWindow) -> Result<HWND, AppError> {
        window
            .hwnd()
            .map(|hwnd| hwnd.0 as HWND)
            .map_err(|_| AppError::OperationFailed)
    }

    pub(super) fn start_drag(window: &WebviewWindow, region: DragRegion) -> Result<(), AppError> {
        let hit = match region {
            DragRegion::Caption => HTCAPTION,
            DragRegion::North => HTTOP,
            DragRegion::NorthEast => HTTOPRIGHT,
            DragRegion::East => HTRIGHT,
            DragRegion::SouthEast => HTBOTTOMRIGHT,
            DragRegion::South => HTBOTTOM,
            DragRegion::SouthWest => HTBOTTOMLEFT,
            DragRegion::West => HTLEFT,
            DragRegion::NorthWest => HTTOPLEFT,
        };
        let target = window.clone();
        window
            .run_on_main_thread(move || {
                let Ok(hwnd) = hwnd(&target) else {
                    return;
                };
                let mut point = POINT::default();
                unsafe {
                    if GetCursorPos(&mut point) == 0 {
                        return;
                    }
                    // WM_NCLBUTTONDOWN takes the two signed screen coordinates in LPARAM.
                    let coordinates = u32::from(point.x as u16) | (u32::from(point.y as u16) << 16);
                    ReleaseCapture();
                    PostMessageW(hwnd, WM_NCLBUTTONDOWN, hit as usize, coordinates as isize);
                }
            })
            .map_err(|_| AppError::OperationFailed)
    }

    fn preference(name: &str) -> Option<u32> {
        let path: Vec<_> = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
            .encode_utf16()
            .chain([0])
            .collect();
        let name: Vec<_> = name.encode_utf16().chain([0]).collect();
        let mut value = 0u32;
        let mut size = size_of::<u32>() as u32;
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                path.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_DWORD,
                ptr::null_mut(),
                ptr::from_mut(&mut value).cast(),
                &mut size,
            )
        };
        (result == 0).then_some(value)
    }

    fn high_contrast() -> bool {
        let size = size_of::<HIGHCONTRASTW>() as u32;
        let mut contrast = HIGHCONTRASTW {
            cbSize: size,
            ..Default::default()
        };
        unsafe {
            SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                size,
                ptr::from_mut(&mut contrast).cast(),
                0,
            ) != 0
                && contrast.dwFlags & HCF_HIGHCONTRASTON != 0
        }
    }

    fn attribute<T>(hwnd: HWND, key: i32, value: &T) -> bool {
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                key as u32,
                ptr::from_ref(value).cast::<c_void>(),
                size_of::<T>() as u32,
            ) >= 0
        }
    }
}
