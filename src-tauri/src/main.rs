#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{process::ExitCode, sync::Arc};

use tauri::{DragDropEvent, Emitter, Manager, WebviewWindowBuilder, WindowEvent};

mod catalog;
mod navigator;
mod portable;
mod protocol;
mod prototype;
mod steam;
mod window;

fn main() -> ExitCode {
    if !portable::check_webview() {
        return ExitCode::FAILURE;
    }
    let data = match portable::data_directory() {
        Ok(data) => data,
        Err(_) => {
            portable::startup_error(
                "无法写入 EXE 旁边的 data 文件夹。请解压完整 ZIP，或将管理器移到有写入权限的文件夹后重试。",
            );
            return ExitCode::FAILURE;
        }
    };
    let activation = protocol::Activation::default();
    activation.receive(std::env::args_os().skip(1));
    let context = tauri::generate_context!();
    let builder = tauri::Builder::default().manage(activation);
    #[cfg(windows)]
    let (context, builder) = {
        use sha2::{Digest, Sha256};

        let Ok(directory) = data.canonicalize() else {
            portable::startup_error("无法识别管理器的 data 文件夹。");
            return ExitCode::FAILURE;
        };
        let mut context = context;
        // Keep the single-instance boundary aligned with each portable data directory.
        let suffix = format!(
            ".{}",
            hex::encode(Sha256::digest(directory.as_os_str().as_encoded_bytes()))
        );
        context.config_mut().identifier.push_str(&suffix);
        let builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, _| {
            let received = app
                .state::<protocol::Activation>()
                .receive(args.into_iter().skip(1));
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
            if received {
                let _ = app.emit("thunderstore-link-pending", ());
            }
        }));
        (context, builder)
    };
    let result = builder
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            let webview = data.join("webview");
            app.manage(Arc::new(lcmm_catalog::Catalog::new(
                data.join("cache/catalog"),
            )));
            app.manage(portable::SettingsFile::new(&data));
            app.manage(navigator::Radar::new(data.join("webview-radar")));
            app.manage(prototype::Prototype::new(data));
            let config = &app.config().app.windows[0];
            let window = WebviewWindowBuilder::from_config(app, config)?
                .data_directory(webview)
                .build()?;
            let target = window.clone();
            window.on_window_event(move |event| {
                if let WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) = event
                    && let Some(id) = target
                        .state::<prototype::Prototype>()
                        .note_share_drop(paths)
                {
                    let _ = target.emit("share-file-dropped", id);
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            steam::game_detect,
            window::window_appearance,
            window::window_system_menu,
            window::window_start_drag,
            prototype::game_launch,
            prototype::profile_create,
            prototype::profile_rename,
            prototype::profile_list,
            prototype::shared_library_list,
            prototype::shared_library_remove,
            prototype::profile_log,
            prototype::profile_copy,
            prototype::profile_delete,
            prototype::profile_migration_pending,
            prototype::profile_migrate,
            prototype::profile_mods,
            prototype::profile_mod_settings,
            prototype::profile_mod_setting_read,
            prototype::profile_mod_setting_save,
            prototype::profile_mod_form,
            prototype::profile_mod_settings_scan,
            prototype::profile_mod_form_save,
            prototype::profile_mod_preset_export,
            prototype::profile_mod_preset_preview,
            prototype::profile_local_import_preview,
            prototype::profile_local_import_apply,
            prototype::profile_repair_preview,
            prototype::profile_repair_apply,
            prototype::profile_share_export_preview,
            prototype::profile_share_export_save,
            prototype::profile_share_import_preview,
            prototype::profile_share_import_apply,
            prototype::profile_mod_updates,
            prototype::profile_change_preview,
            prototype::profile_change_apply,
            prototype::install_preview,
            prototype::install_apply,
            prototype::task_cancel,
            protocol::protocol_take,
            protocol::protocol_status,
            protocol::protocol_set_enabled,
            navigator::navigator_bridge_status,
            navigator::navigator_bridge_install,
            navigator::navigator_open,
            navigator::navigator_connect,
            navigator::navigator_disconnect,
            catalog::catalog_categories,
            catalog::catalog_search,
            catalog::catalog_detail,
            catalog::catalog_resolve_link,
            catalog::catalog_versions,
            catalog::catalog_cover
        ])
        .run(context);
    if result.is_err() {
        portable::startup_error(
            "无法打开管理器窗口。请关闭其他从此目录运行的管理器，检查 data 文件夹的写入权限和 WebView2 Runtime 后重试。",
        );
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
