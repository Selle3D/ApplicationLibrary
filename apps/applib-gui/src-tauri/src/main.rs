//! The window: a thin layer over `applib-app`. The front end can only call the commands
//! registered here.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
#[cfg(windows)]
mod menu;

/// Whether the window may load `url`: only the app itself.
fn stays_in_app(url: &tauri::Url) -> bool {
    match url.scheme() {
        "tauri" | "about" => true,
        "http" | "https" => {
            url.host_str() == Some("tauri.localhost")
                || (cfg!(debug_assertions)
                    && url.host_str() == Some("127.0.0.1")
                    && url.port() == Some(1430))
        }
        _ => false,
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri::plugin::Builder::<tauri::Wry>::new("navigation-guard")
                .on_navigation(|_, url| stays_in_app(url))
                .build(),
        )
        .setup(|app| {
            let theme = applib_app::settings::load().map(|s| s.theme);
            commands::show_theme(app.handle(), theme.unwrap_or_default());
            #[cfg(windows)]
            if let Some(window) = tauri::Manager::get_webview_window(app, "main") {
                menu::tidy(&window);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::state,
            commands::choose_library,
            commands::choose_adtwrap,
            commands::set_adtwrap,
            commands::set_vulnerabilities,
            commands::check,
            commands::name_products,
            commands::set_theme,
            commands::set_search,
            commands::search,
            commands::versions,
            commands::add,
            commands::download,
            commands::scan,
            commands::verify,
            commands::hit_icon,
            commands::info,
            commands::open_link,
            commands::icons,
            commands::untrack,
            commands::open_folder,
            commands::create_package,
        ])
        .run(tauri::generate_context!())
        .expect("the window");
}
