//! OpenRevo Linux Port — 应用入口。
//!
//! 与 Windows 版保持同一套前端契约，后端替换为 Linux 原生硬件通道。

pub mod commands;
pub mod hal;
pub mod state;

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

use state::AppState;

/// 单实例锁（flock），避免托盘出现多份。
fn acquire_single_instance() -> bool {
    use std::os::unix::io::AsRawFd;
    let path = std::env::temp_dir().join("open-revo.lock");
    let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&path)
    else {
        return true;
    };
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        return false;
    }
    // 锁随进程存活（故意泄漏 fd）
    std::mem::forget(file);
    true
}

fn show_main(app: &tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

fn toggle_main(app: &tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        match win.is_visible() {
            Ok(true) => {
                let _ = win.hide();
            }
            _ => {
                let _ = win.show();
                let _ = win.set_focus();
            }
        }
    }
}

fn build_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "打开控制台", true, None::<&str>)?;
    let hide = MenuItem::with_id(app, "hide", "隐藏到托盘", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出 OpenRevo", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &hide, &quit])?;

    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_main(app),
            "hide" => {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.hide();
                }
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_main(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    builder.build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    if !acquire_single_instance() {
        eprintln!("OpenRevo 已在运行（单实例锁）");
        return;
    }

    let app_state = AppState::new();

    tauri::Builder::default()
        .manage(app_state)
        .setup(|app| {
            commands::system::boot_trace(
                "APP_START",
                &format!("v{} pid {} 后端启动", env!("CARGO_PKG_VERSION"), std::process::id()),
            );

            // 主窗口：与上游一致的迷你抽屉尺寸 + 无边框透明
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("OpenRevo")
                .inner_size(395.0, 622.0)
                .min_inner_size(340.0, 220.0)
                .decorations(false)
                .transparent(true)
                .resizable(true)
                .visible(true)
                .build()?;

            commands::system::boot_trace("WINDOW_CREATED", "主窗口已创建");

            if let Err(e) = build_tray(app.handle()) {
                eprintln!("[tray] 初始化失败（可能缺少 libayatana-appindicator）: {e}");
            }

            // 显卡后端偏好：环境变量 > 配置项 > 自动
            {
                let st = app.state::<AppState>();
                let pref = hal::gpumux::preferred_from_env().or_else(|| {
                    st.get("gpu_mux_backend")
                        .and_then(|v| v.as_str().map(|s| s.to_string()))
                        .and_then(|s| hal::gpumux::Tool::from_name(&s))
                });
                hal::gpumux::set_preferred(pref);
            }

            // 全局热键（evdev）：命中后广播到前端
            let handle = app.handle().clone();
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            hal::hotkeys::spawn_listener(stop, move |action| {
                let _ = handle.emit("shortcut-triggered", action.to_string());
            });

            // 后台遥测广播：前端 listen('hardware-state-updated') 依赖它做实时刷新，
            // 否则只能靠 App.tsx 里 10s 一次的轮询，温度/风扇读数会明显滞后。
            let tick = app.handle().clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_millis(2000));
                let snapshot = {
                    let state = tick.state::<AppState>();
                    commands::build_hardware_state(&state)
                };
                let _ = tick.emit("hardware-state-updated", snapshot);
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // ── 硬件核心 ──
            commands::hw::get_hardware_status,
            commands::hw::get_model_capabilities,
            commands::hw::set_power_mode,
            commands::hw::get_turbo_submode_state,
            commands::hw::set_turbo_submode,
            commands::hw::apply_turbo_profile,
            commands::hw::set_turbo_oc_enabled,
            commands::hw::set_fan_boost,
            commands::hw::set_bld_fan_speed_cap,
            commands::hw::get_power_settings,
            commands::hw::set_battery_limit,
            commands::hw::set_battery_mode,
            commands::hw::set_battery_hardware_limit,
            commands::hw::set_unlock_battery_power_limit,
            commands::hw::set_power_option,
            commands::hw::set_sleep_guard_option,
            commands::hw::set_master_sleep_guard,
            commands::hw::set_sleep_auto_office,
            commands::hw::get_device_switches,
            commands::hw::set_device_switch,
            commands::hw::set_win_key_locked,
            commands::hw::get_display_brightness,
            commands::hw::set_display_brightness,
            commands::hw::get_display_monitors,
            commands::hw::switch_refresh_rate,
            commands::hw::set_display_monitor_refresh_rate,
            commands::hw::set_auto_min_refresh_on_battery,
            commands::hw::get_miniled_support,
            commands::hw::get_miniled_status,
            commands::hw::set_miniled_status,
            commands::hw::turn_off_screen,
            commands::hw::get_gpu_mode_info,
            commands::hw::set_gpu_mode,
            commands::hw::hot_switch_gpu_mode,
            commands::hw::get_gpu_mux_tool_status,
            commands::hw::get_gpu_mux_backends,
            commands::hw::set_gpu_mux_backend,
            commands::hw::set_experimental_igpu_unlock,
            commands::hw::get_gpu_tuning_capabilities,
            commands::hw::get_cpu_freq_info,
            commands::hw::set_cpu_freq_limit,
            commands::hw::reset_cpu_freq_limit,
            commands::hw::set_cpu_safety_guard,
            commands::hw::get_windows_power_schemes,
            commands::hw::set_active_windows_power_scheme,
            commands::hw::restore_official_power_plan,
            commands::hw::toggle_oem_service,
            // ── 灯效 ──
            commands::lighting::get_lighting_status,
            commands::lighting::get_lighting_state,
            commands::lighting::get_lighting_runtime_status,
            commands::lighting::get_keyboard_hardware_info,
            commands::lighting::apply_keyboard_lighting,
            commands::lighting::apply_lightbar_lighting,
            commands::lighting::apply_hinge_lighting,
            commands::lighting::apply_logo_lighting,
            commands::lighting::apply_four_zone_colors,
            commands::lighting::apply_lighting_hardware_override,
            commands::lighting::get_lighting_hardware_override,
            commands::lighting::set_keyboard_engine,
            commands::lighting::set_streamer_fps,
            commands::lighting::set_lighting_sleep_timer,
            commands::lighting::set_ceremony_enabled,
            commands::lighting::save_current_lighting_as_startup,
            commands::lighting::trigger_lighting_welcome,
            commands::lighting::get_custom_brfx_list,
            commands::lighting::save_custom_brfx,
            commands::lighting::apply_custom_brfx_script,
            commands::lighting::clear_custom_brfx_script,
            commands::lighting::open_brfx_in_notepad,
            commands::lighting::set_custom_fx_text,
            commands::lighting::get_custom_fx_text,
            commands::lighting::get_keyboard_sleep_timeout,
            commands::lighting::set_keyboard_sleep_timeout,
            commands::lighting::set_auto_fallback_kb_on_battery,
            commands::lighting::get_auto_fallback_kb_on_battery,
            // ── 调校 ──
            commands::tuning::get_custom_profile,
            commands::tuning::reset_custom_profile_to_defaults,
            commands::tuning::apply_custom_profile,
            commands::tuning::apply_live_custom_tweak,
            commands::tuning::apply_fan_curve_live,
            commands::tuning::apply_fan_curve_linked,
            commands::tuning::toggle_fan_curve_control,
            commands::tuning::toggle_fan_isolated_output,
            commands::tuning::toggle_fan_ramp_rate,
            commands::tuning::get_fan_table_status,
            commands::tuning::get_default_builtin_presets,
            commands::tuning::get_profiles_list,
            commands::tuning::get_active_profile_id,
            commands::tuning::set_active_profile_id,
            commands::tuning::save_profile_preset,
            commands::tuning::create_profile_preset,
            commands::tuning::reset_profile_preset,
            commands::tuning::rename_profile_preset,
            commands::tuning::delete_profile_preset,
            commands::tuning::import_profile_preset,
            commands::tuning::export_profile_preset,
            commands::tuning::open_profiles_folder,
            commands::tuning::get_bios_advanced_menu_status,
            commands::tuning::toggle_bios_advanced_menu,
            commands::tuning::get_raw_ec_capabilities,
            commands::tuning::raw_ec_read,
            commands::tuning::raw_ec_write,
            commands::tuning::raw_mailbox_invoke,
            commands::tuning::get_gpu_power_state_truth,
            commands::tuning::apply_gpu_tuning_state,
            commands::tuning::emergency_hard_unlock_gpu,
            commands::tuning::heal_gpu_power_contract,
            commands::tuning::heal_cpu_power_contract,
            commands::tuning::get_display_tuning_state,
            commands::tuning::set_display_tuning_enabled,
            commands::tuning::apply_display_color_preset,
            commands::tuning::import_color_preset_content,
            commands::tuning::reset_display_tuning,
            commands::tuning::reset_color_preset_to_default,
            commands::tuning::get_color_calibration_state,
            commands::tuning::apply_color_profile,
            commands::tuning::set_color_calibration_enabled,
            commands::tuning::import_custom_color_profile,
            commands::tuning::delete_custom_color_profile,
            commands::tuning::get_gpu_oc_state,
            commands::tuning::set_gpu_clock_offsets,
            commands::tuning::reset_gpu_tuning,
            commands::tuning::get_gpu_tuning_info,
            commands::tuning::emit_profile_change,
            // ── 系统 ──
            commands::system::get_app_config,
            commands::system::save_app_config,
            commands::system::get_classic_webview,
            commands::system::set_classic_webview,
            commands::system::get_update_channel,
            commands::system::set_update_channel,
            commands::system::get_mini_auto_hide,
            commands::system::set_mini_auto_hide,
            commands::system::get_wake_window_mode,
            commands::system::set_wake_window_mode,
            commands::system::get_log_status,
            commands::system::set_log_level,
            commands::system::set_log_filter,
            commands::system::open_log_file,
            commands::system::plugin_log,
            commands::system::get_user_data_dir_info,
            commands::system::open_user_data_dir,
            commands::system::clear_user_data_dir,
            commands::system::migrate_user_data_dir,
            commands::system::open_plugins_dir,
            commands::system::set_autostart_enabled,
            commands::system::restart_app,
            commands::system::reboot_computer,
            commands::system::check_for_updates_cmd,
            commands::system::download_and_install_update_cmd,
            commands::system::get_osd_config,
            commands::system::set_osd_config,
            commands::system::save_osd_config,
            commands::system::trigger_osd_preview,
            commands::system::show_osd_window,
            commands::system::hide_osd_window,
            commands::system::report_window_visibility,
            commands::system::get_telemetry_heartbeat_status,
            commands::system::register_telemetry_consumer,
            commands::system::unregister_telemetry_consumer,
            commands::system::emit_plugin_broadcast,
            commands::system::get_active_skin,
            commands::system::set_active_skin,
            commands::system::get_active_background,
            commands::system::set_active_background,
            commands::system::open_external_url,
            commands::system::write_clipboard,
            commands::system::get_boot_log,
            commands::system::frontend_ready,
            commands::system::get_models_file_path,
            commands::system::reload_model_profiles,
            commands::system::open_models_in_notepad,
            commands::system::export_models_json,
            commands::system::import_models_json,
            commands::system::get_model_profile_info,
            commands::system::get_module_toggles,
            commands::system::set_module_enabled,
            commands::system::export_device_diagnostic_report,
            commands::system::get_cloud_icc_identity,
            commands::system::fetch_cloud_icc_profile,
            // ── 插件 / 监听器 / 快捷键 / 挂件 ──
            commands::plugin::get_custom_plugins,
            commands::plugin::reload_plugins,
            commands::plugin::set_custom_plugin_enabled,
            commands::plugin::set_plugin_enabled_unified,
            commands::plugin::uninstall_plugin,
            commands::plugin::install_plugin_from_url,
            commands::plugin::get_plugin_manifest,
            commands::plugin::get_plugin_service_status,
            commands::plugin::start_plugin_service,
            commands::plugin::stop_plugin_service,
            commands::plugin::get_plugin_host_capabilities,
            commands::plugin::list_plugin_files,
            commands::plugin::read_plugin_file,
            commands::plugin::write_plugin_file,
            commands::plugin::delete_plugin_file,
            commands::plugin::load_plugin_html,
            commands::plugin::load_plugin_theme_css,
            commands::plugin::load_plugin_background_css,
            commands::plugin::get_plugin_storage,
            commands::plugin::set_plugin_storage,
            commands::plugin::get_registered_watchers,
            commands::plugin::register_custom_watcher,
            commands::plugin::unregister_custom_watcher,
            commands::plugin::trigger_watcher_manual,
            commands::plugin::set_plugin_watchers,
            commands::plugin::get_plugin_watchers,
            commands::plugin::get_registered_shortcuts,
            commands::plugin::register_custom_shortcut,
            commands::plugin::unregister_custom_shortcut,
            commands::plugin::check_hotkey_conflict,
            commands::plugin::trigger_shortcut_action,
            commands::plugin::get_running_widgets,
            commands::plugin::open_custom_widget,
            commands::plugin::close_custom_widget,
            commands::plugin::widget_ready,
            // ── 水冷机 ──
            commands::water::get_water_cooler_status,
            commands::water::get_water_cooler_enabled,
            commands::water::set_water_cooler_enabled,
            commands::water::scan_water_cooler_devices,
            commands::water::pair_water_cooler,
            commands::water::select_water_cooler,
            commands::water::reconnect_water_cooler,
            commands::water::start_water_cooler,
            commands::water::stop_water_cooler,
            commands::water::reset_water_cooler,
            commands::water::fill_water_cooler,
            commands::water::set_water_cooler_speed,
            commands::water::set_water_cooler_strategy,
            commands::water::set_water_cooler_pump_thresholds,
            commands::water::set_water_cooler_led,
            // ── 窗口 ──
            commands::window::resize_window,
            commands::window::fit_mini_window_height,
            commands::window::toggle_maximize_window,
            commands::window::toggle_screen_flip,
        ])
        .run(tauri::generate_context!())
        .expect("OpenRevo 启动失败");
}
