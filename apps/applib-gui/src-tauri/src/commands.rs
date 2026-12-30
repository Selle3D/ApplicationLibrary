//! What the front end may ask for. Work runs off the window's own thread, and an error
//! comes back as the text to show.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use applib_app::{Program, adtwrap, security, settings};
use applib_core::Library;
use applib_types::relpath::relative_path_problem;
use applib_types::{
    Hit, Info, LibraryView, Packaged, Settings, SourceKind, Step, Theme, Variant, Wish,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tauri_plugin_dialog::DialogExt;

type R<T> = Result<T, String>;

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> R<T> + Send + 'static) -> R<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(text)?
}

fn program() -> R<Program> {
    let s = settings::load().map_err(text)?;
    let library = s.library.ok_or("Choose a library folder first")?;
    Program::open(Path::new(&library)).map_err(text)
}

/// Sends what is being done to whoever asked for it as `job`.
fn teller(app: AppHandle, job: String) -> impl Fn(Step) + Sync {
    #[derive(Clone, Serialize)]
    struct Progress<'a> {
        job: &'a str,
        #[serde(flatten)]
        step: Step,
    }
    move |step| {
        let _ = app.emit("progress", Progress { job: &job, step });
    }
}

#[derive(Serialize)]
pub struct State {
    settings: Settings,
    library: Option<LibraryView>,
    /// Why the chosen library does not open.
    problem: Option<String>,
}

#[tauri::command]
pub async fn state() -> R<State> {
    blocking(|| {
        let settings = settings::load().map_err(text)?;
        let (library, problem) = match &settings.library {
            None => (None, None),
            Some(_) => match program().and_then(|p| p.view().map_err(text)) {
                Ok(mut v) => {
                    if !settings.vulnerabilities {
                        security::without(&mut v);
                    }
                    (Some(v), None)
                }
                Err(e) => (None, Some(e)),
            },
        };
        Ok(State {
            settings,
            library,
            problem,
        })
    })
    .await
}

/// Asks for a folder and makes a library of it, or opens the one there; false when no
/// folder was picked.
#[tauri::command]
pub async fn choose_library(app: AppHandle) -> R<bool> {
    blocking(move || {
        let Some(folder) = app
            .dialog()
            .file()
            .set_title("Choose the library's folder")
            .blocking_pick_folder()
        else {
            return Ok(false);
        };
        let folder = folder.into_path().map_err(text)?;
        Library::init(&folder).map_err(text)?;
        let mut s = settings::load().map_err(text)?;
        s.library = Some(folder.display().to_string());
        settings::save(&s).map_err(text)?;
        Ok(true)
    })
    .await
}

#[tauri::command]
pub async fn choose_adtwrap(app: AppHandle) -> R<bool> {
    blocking(move || {
        let Some(exe) = app
            .dialog()
            .file()
            .set_title("Choose adtwrap.exe")
            .add_filter("adtwrap", &["exe"])
            .blocking_pick_file()
        else {
            return Ok(false);
        };
        let mut s = settings::load().map_err(text)?;
        s.adtwrap.exe = Some(exe.into_path().map_err(text)?.display().to_string());
        settings::save(&s).map_err(text)?;
        Ok(true)
    })
    .await
}

#[tauri::command]
pub async fn set_adtwrap(enabled: bool) -> R<()> {
    blocking(move || {
        let mut s = settings::load().map_err(text)?;
        s.adtwrap.enabled = enabled;
        settings::save(&s).map_err(text)
    })
    .await
}

#[tauri::command]
pub async fn set_vulnerabilities(enabled: bool) -> R<()> {
    blocking(move || {
        let mut s = settings::load().map_err(text)?;
        s.vulnerabilities = enabled;
        settings::save(&s).map_err(text)
    })
    .await
}

/// Looks for reported security flaws, in one application or in all; only when the user has
/// turned it on.
#[tauri::command]
pub async fn check(
    app: AppHandle,
    job: String,
    source: Option<SourceKind>,
    id: Option<String>,
) -> R<()> {
    blocking(move || {
        if !settings::load().map_err(text)?.vulnerabilities {
            return Err("Looking for security flaws is turned off in Settings".into());
        }
        let p = program()?;
        let only = match (source, id) {
            (Some(s), Some(id)) => Some(p.app(s, &id).map_err(text)?),
            _ => None,
        };
        p.check(only.as_ref(), &teller(app, job)).map_err(text)?;
        Ok(())
    })
    .await
}

/// Keeps what NVD calls an application; nothing to have it guessed.
#[tauri::command]
pub async fn name_products(source: SourceKind, id: String, products: Option<Vec<String>>) -> R<()> {
    blocking(move || {
        let p = program()?;
        let a = p.app(source, &id).map_err(text)?;
        p.name_products(&a, products).map_err(text)
    })
    .await
}

/// The window's frame and its page both follow this.
pub fn show_theme(app: &AppHandle, theme: Theme) {
    app.set_theme(match theme {
        Theme::System => None,
        Theme::Light => Some(tauri::Theme::Light),
        Theme::Dark => Some(tauri::Theme::Dark),
    });
}

#[tauri::command]
pub async fn set_theme(app: AppHandle, theme: Theme) -> R<()> {
    blocking(move || {
        let mut s = settings::load().map_err(text)?;
        s.theme = theme;
        settings::save(&s).map_err(text)?;
        show_theme(&app, theme);
        Ok(())
    })
    .await
}

/// The only source to search, or every one.
#[tauri::command]
pub async fn set_search(only: Option<SourceKind>) -> R<()> {
    blocking(move || {
        let mut s = settings::load().map_err(text)?;
        s.search_only = only;
        settings::save(&s).map_err(text)
    })
    .await
}

#[tauri::command]
pub async fn search(source: SourceKind, query: String) -> R<Vec<Hit>> {
    blocking(move || applib_app::search(source, &query).map_err(text)).await
}

#[tauri::command]
pub async fn versions(source: SourceKind, id: String) -> R<Vec<String>> {
    blocking(move || applib_app::versions(source, &id).map_err(text)).await
}

/// What was kept, in a sentence, and whether it needs internet to install.
#[tauri::command]
pub async fn add(
    app: AppHandle,
    job: String,
    source: SourceKind,
    id: String,
    wish: Wish,
) -> R<(String, bool)> {
    blocking(move || {
        let kept = program()?
            .add(source, &id, &wish, &teller(app, job))
            .map_err(text)?;
        let m = &kept.media;
        Ok((m.kept(kept.already), !m.needs_internet.is_empty()))
    })
    .await
}

#[tauri::command]
pub async fn download(
    app: AppHandle,
    job: String,
    source: SourceKind,
    id: String,
    variant: Variant,
    version: String,
) -> R<()> {
    blocking(move || {
        let p = program()?;
        let a = p.app(source, &id).map_err(text)?;
        p.download(&a, &variant, Some(&version), &teller(app, job))
            .map_err(text)?;
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn scan(app: AppHandle, job: String) -> R<()> {
    blocking(move || {
        program()?.scan(&teller(app, job)).map_err(text)?;
        Ok(())
    })
    .await
}

/// How many versions were checked, and what is wrong.
#[tauri::command]
pub async fn verify(app: AppHandle, job: String) -> R<(usize, Vec<String>)> {
    blocking(move || program()?.verify(&teller(app, job)).map_err(text)).await
}

#[tauri::command]
pub async fn hit_icon(hit: Hit) -> R<Option<String>> {
    blocking(move || Ok(applib_app::hit_icon(&hit))).await
}

/// What the source tells of the version in a folder of the library.
#[tauri::command]
pub async fn info(source: SourceKind, folder: String) -> R<Option<Info>> {
    blocking(move || {
        let p = program()?;
        let path = folder_in(&p.library, &folder)?;
        Ok(p.info(source, &path))
    })
    .await
}

/// Opens a page in the user's own browser.
#[tauri::command]
pub async fn open_link(url: String) -> R<()> {
    blocking(move || {
        let parsed = tauri::Url::parse(&url).map_err(text)?;
        if !matches!(parsed.scheme(), "https" | "http") {
            return Err(format!("{url} is not a web address"));
        }
        tauri_plugin_opener::open_url(parsed.as_str(), None::<&str>).map_err(text)
    })
    .await
}

/// The applications' icons, but for the known ones.
#[tauri::command]
pub async fn icons(known: Vec<String>) -> R<HashMap<String, String>> {
    blocking(move || program()?.icons(&known).map_err(text)).await
}

#[tauri::command]
pub async fn untrack(source: SourceKind, id: String) -> R<()> {
    blocking(move || program()?.library.untrack(source, &id).map_err(text)).await
}

/// A folder the library view named, as a full path.
fn folder_in(library: &Library, folder: &str) -> R<PathBuf> {
    if let Some(why) = relative_path_problem(folder) {
        return Err(format!("{folder} {why}"));
    }
    let path = library.root().join(folder);
    if path.is_dir() {
        Ok(path)
    } else {
        Err(format!("{} is not there any more", path.display()))
    }
}

#[tauri::command]
pub async fn open_folder(folder: String) -> R<()> {
    blocking(move || {
        let path = folder_in(&program()?.library, &folder)?;
        let explorer = std::env::var_os("SystemRoot")
            .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
            .join("explorer.exe");
        std::process::Command::new(explorer)
            .arg(path)
            .spawn()
            .map_err(text)?;
        Ok(())
    })
    .await
}

/// What adtwrap answered, and what became of the dependencies.
#[tauri::command]
pub async fn create_package(source: SourceKind, id: String, folder: String) -> R<Packaged> {
    blocking(move || {
        let p = program()?;
        let path = folder_in(&p.library, &folder)?;
        let app = p.app(source, &id).map_err(text)?;
        let (_, media) = p
            .library
            .media(&app)
            .map_err(text)?
            .0
            .into_iter()
            .find(|(f, _)| *f == path)
            .ok_or("That version is not in the library any more")?;
        let set = settings::load().map_err(text)?.adtwrap;
        adtwrap::create_package(&set, &path, &media).map_err(text)
    })
    .await
}
