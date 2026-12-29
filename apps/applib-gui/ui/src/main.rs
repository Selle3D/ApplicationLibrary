//! The window's front end. Built by Trunk to WebAssembly and loaded by Tauri; all file and
//! network work happens in the backend's commands.

mod add;
mod api;
mod library;
mod settings;
mod table;
mod updates;

use std::collections::HashMap;

pub use applib_types::size;
use applib_types::{LibraryView, SourceKind, Status, Step, Variant};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Library,
    Add,
    Updates,
    Settings,
}

/// The application whose page is open.
#[derive(Clone, PartialEq)]
pub struct Selected {
    pub source: SourceKind,
    pub id: String,
}

#[derive(Clone, PartialEq)]
pub struct Notice {
    pub text: String,
    pub bad: bool,
}

/// What every page shares.
#[derive(Clone, Copy)]
pub struct Ctx {
    pub state: RwSignal<Option<api::State>>,
    pub page: RwSignal<Page>,
    /// What is running, by job, and how far it is.
    pub jobs: RwSignal<HashMap<String, Step>>,
    /// Jobs that failed, and why, until they are tried again.
    pub failed: RwSignal<HashMap<String, String>>,
    pub notice: RwSignal<Option<Notice>>,
    pub selected: RwSignal<Option<Selected>>,
    /// The ticked updates are being downloaded, whichever page is open.
    pub updating: RwSignal<bool>,
    /// The pictures of applications and of what searches found, by their key; empty for one
    /// that has none.
    pub icons: RwSignal<HashMap<String, String>>,
}

pub const SCAN: &str = "scan";

/// Names the download of one version.
pub fn job(source: SourceKind, id: &str, variant: &Variant, version: &str) -> String {
    format!("{source}/{id}/{}/{version}", variant.folder())
}

impl Ctx {
    pub fn library(self) -> Option<LibraryView> {
        self.state.with(|s| s.as_ref()?.library.clone())
    }

    /// Opens the application's page.
    pub fn show(self, source: SourceKind, id: &str) {
        self.selected.set(Some(Selected {
            source,
            id: id.into(),
        }));
        self.page.set(Page::Library);
    }

    pub fn say(self, text: impl Into<String>) {
        let n = Notice {
            text: text.into(),
            bad: false,
        };
        self.notice.set(Some(n.clone()));
        // Good news goes away by itself; an error stays until it is dismissed.
        set_timeout(
            move || {
                if self.notice.with_untracked(|now| now.as_ref() == Some(&n)) {
                    self.notice.set(None);
                }
            },
            std::time::Duration::from_secs(7),
        );
    }

    pub fn fail(self, text: impl Into<String>) {
        self.notice.set(Some(Notice {
            text: text.into(),
            bad: true,
        }));
    }

    pub async fn reload(self) {
        match api::call("state", json!({})).await {
            Ok(s) => self.state.set(Some(s)),
            Err(e) => self.fail(e),
        }
        // They come after, so that the list never waits for its pictures.
        spawn_local(async move {
            let known: Vec<String> = self.icons.with_untracked(|i| {
                i.iter()
                    .filter(|(_, url)| !url.is_empty())
                    .map(|(key, _)| key.clone())
                    .collect()
            });
            let new: Result<HashMap<String, String>, String> =
                api::call("icons", json!({ "known": known })).await;
            if let Ok(new) = new
                && !new.is_empty()
            {
                self.icons.update(|i| i.extend(new));
            }
        });
    }

    pub fn running(self, job: &str) -> bool {
        self.jobs.with(|j| j.contains_key(job))
    }

    pub fn start(self, job: &str, text: &str) {
        self.failed.update(|f| {
            f.remove(job);
        });
        self.jobs.update(|j| {
            j.insert(job.into(), text.into());
        });
    }

    pub fn end(self, job: &str) {
        self.jobs.update(|j| {
            j.remove(job);
        });
    }

    pub fn scan(self) {
        if self.running(SCAN) {
            return;
        }
        self.start(SCAN, "Scanning");
        spawn_local(async move {
            let r: Result<(), String> = api::call("scan", json!({ "job": SCAN })).await;
            self.end(SCAN);
            match r {
                Ok(()) => {
                    self.reload().await;
                    match self.updates() {
                        0 => self.say("Scan finished. No newer versions."),
                        1 => self.say("Scan finished. 1 update available."),
                        n => self.say(format!("Scan finished. {n} updates available.")),
                    }
                }
                Err(e) => self.fail(e),
            }
        });
    }

    pub fn updates(self) -> usize {
        self.library().map_or(0, |l| {
            l.apps
                .iter()
                .flat_map(|a| &a.variants)
                .filter(|v| v.status == Status::Update)
                .count()
        })
    }

    /// Downloads one version; true when it is in the library after.
    pub async fn download(
        self,
        source: SourceKind,
        id: &str,
        variant: &Variant,
        version: &str,
    ) -> bool {
        let job = job(source, id, variant, version);
        if self.running(&job) {
            return false;
        }
        self.start(&job, "Starting");
        let r: Result<(), String> = api::call(
            "download",
            json!({ "job": job, "source": source, "id": id, "variant": variant, "version": version }),
        )
        .await;
        self.end(&job);
        match r {
            Ok(()) => {
                self.reload().await;
                true
            }
            Err(e) => {
                self.failed.update(|f| {
                    f.insert(job, e);
                });
                false
            }
        }
    }
}

pub fn ctx() -> Ctx {
    expect_context()
}

/// A record's UTC time in the user's own time zone and format.
pub fn when(utc: &str) -> String {
    let d = js_sys::Date::new(&utc.into());
    if d.get_time().is_nan() {
        return utc.into();
    }
    String::from(d.to_locale_string("sv-SE", &wasm_bindgen::JsValue::UNDEFINED))
        .chars()
        .take(16)
        .collect()
}

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(App);
}

#[component]
fn App() -> impl IntoView {
    let c = Ctx {
        state: RwSignal::new(None),
        page: RwSignal::new(Page::Library),
        jobs: RwSignal::default(),
        failed: RwSignal::default(),
        notice: RwSignal::new(None),
        selected: RwSignal::new(None),
        updating: RwSignal::new(false),
        icons: RwSignal::default(),
    };
    provide_context(c);
    spawn_local(async move {
        api::on_progress(move |job, step| {
            // One that arrives after its job ended must not start it again.
            c.jobs.update(|j| {
                if let Some(t) = j.get_mut(&job) {
                    *t = step;
                }
            });
        })
        .await;
        c.reload().await;
    });
    let ready = Memo::new(move |_| {
        c.state
            .with(|s| s.as_ref().is_some_and(|s| s.library.is_some()))
    });
    let loaded = Memo::new(move |_| c.state.with(Option::is_some));
    view! {
        <Show when=move || loaded.get() fallback=|| view! { <p class="hush pad">"Opening the library…"</p> }>
            <Show when=move || ready.get() || c.page.get() == Page::Settings fallback=|| view! { <Welcome/> }>
                <Top/>
                <main>
                    {move || match c.page.get() {
                        Page::Library => library::Library().into_any(),
                        Page::Add => add::Add().into_any(),
                        Page::Updates => updates::Updates().into_any(),
                        Page::Settings => settings::SettingsPage().into_any(),
                    }}
                </main>
            </Show>
        </Show>
        <div role="status" aria-live="polite">
            {move || c.notice.get().map(|n| view! {
                <div class="notice" class:bad=n.bad>
                    <p>{n.text}</p>
                    <button class="plain" on:click=move |_| c.notice.set(None)>"Dismiss"</button>
                </div>
            })}
        </div>
    }
}

/// An application's picture, or its initials on a tile of its own colour.
#[component]
pub fn Icon(key: String, name: String) -> impl IntoView {
    let c = ctx();
    let initials: String = name
        .split_whitespace()
        .filter_map(|w| w.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .collect::<String>()
        .to_uppercase();
    let hue = name
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b.into()))
        % 360;
    let url = Memo::new(move |_| {
        c.icons
            .with(|i| i.get(&key).filter(|u| !u.is_empty()).cloned())
    });
    move || match url.get() {
        Some(url) => view! { <img class="icon" src=url alt=""/> }.into_any(),
        None => view! {
            <span class="icon" aria-hidden="true" style=format!("background:hsl({hue} 45% 42%)")>
                {initials.clone()}
            </span>
        }
        .into_any(),
    }
}

#[component]
fn Top() -> impl IntoView {
    let c = ctx();
    let tab = move |page: Page, name: &'static str| {
        view! {
            <button
                class="tab"
                aria-current=move || (c.page.get() == page).then_some("page")
                on:click=move |_| {
                    c.selected.set(None);
                    c.page.set(page);
                }
            >
                {name}
                {move || (page == Page::Updates && c.updates() > 0)
                    .then(|| view! { <span class="count">{c.updates()}</span> })}
            </button>
        }
    };
    let scanned = move || match c.jobs.with(|j| j.get(SCAN).cloned()) {
        Some(s) => s.text,
        None => match c.library().and_then(|l| l.scanned_at) {
            Some(at) => format!("Last scan {}", when(&at)),
            None => "Not scanned yet".into(),
        },
    };
    view! {
        <header>
            <nav aria-label="Pages">
                {tab(Page::Library, "Library")}
                {tab(Page::Add, "Add")}
                {tab(Page::Updates, "Updates")}
                {tab(Page::Settings, "Settings")}
            </nav>
            <span class="hush scanned">{scanned}</span>
            <button
                class="main"
                disabled=move || c.running(SCAN) || c.library().is_none_or(|l| l.apps.is_empty())
                on:click=move |_| c.scan()
            >
                "Scan now"
            </button>
        </header>
    }
}

/// Before there is a library, or when the chosen one does not open.
#[component]
fn Welcome() -> impl IntoView {
    let c = ctx();
    let state = move || c.state.get();
    view! {
        <section class="welcome">
            <div class="shelf big" aria-hidden="true">
                <span class="spine"></span><span class="spine"></span><span class="spine"></span>
                <span class="slot"></span>
            </div>
            <h1>"Application Library"</h1>
            {move || match state().and_then(|s| Some((s.settings.library?, s.problem?))) {
                Some((path, why)) => view! {
                    <p>{format!("The library at {path} could not be opened.")}</p>
                    <p class="bad">{why}</p>
                    <button class="main" on:click=move |_| spawn_local(c.reload())>"Try again"</button>
                }.into_any(),
                None => view! {
                    <p>"Choose the folder where installers are kept. It can be on a file share, and others can use the same one."</p>
                }.into_any(),
            }}
            <button class="main" on:click=move |_| settings::choose_library(c)>"Choose folder"</button>
        </section>
    }
}

/// What a job is doing, and for a download how much of it is here. Nothing without a job.
#[component]
pub fn Doing(#[prop(into)] job: Signal<String>) -> impl IntoView {
    let c = ctx();
    let step = Memo::new(move |_| c.jobs.with(|j| job.with(|k| j.get(k).cloned())));
    // Apart, so that a screen reader is told what is being done and not each percent.
    let text = Memo::new(move |_| step.with(|s| s.as_ref().map(|s| s.text.clone())));
    let part = Memo::new(move |_| step.with(|s| s.as_ref().and_then(|s| s.part)));
    let measured = Memo::new(move |_| part.get().is_some_and(|p| p.percent().is_some()));
    let percent = move || part.get().and_then(|p| p.percent()).unwrap_or_default();
    view! {
        <div class="doing">
            <span role="status">{text}</span>
            <Show when=move || measured.get()>
                <progress max="100" value=move || percent().to_string() aria-label="Downloaded"></progress>
            </Show>
            <span class="number">{move || part.get().map(|p| p.to_string())}</span>
        </div>
    }
}
