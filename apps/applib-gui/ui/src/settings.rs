use applib_types::{SourceKind, Theme};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use crate::{Ctx, Page, api, ctx};

const VERIFY: &str = "verify";

pub fn choose_library(c: Ctx) {
    spawn_local(async move {
        match api::call::<bool>("choose_library", json!({})).await {
            Ok(true) => {
                c.selected.set(None);
                c.reload().await;
                c.page.set(Page::Library);
            }
            Ok(false) => {}
            Err(e) => c.fail(e),
        }
    });
}

#[component]
pub fn SettingsPage() -> impl IntoView {
    let c = ctx();
    let set = move || c.state.get().map(|s| s.settings).unwrap_or_default();
    let problems = RwSignal::new(Vec::<String>::new());
    let verify = move |_| {
        c.start(VERIFY, "Checking");
        spawn_local(async move {
            let r: Result<(usize, Vec<String>), String> =
                api::call("verify", json!({ "job": VERIFY })).await;
            c.end(VERIFY);
            match r {
                Ok((n, p)) => {
                    if p.is_empty() {
                        c.say(format!(
                            "Checked {n} versions. Every file is as it was downloaded."
                        ));
                    } else {
                        c.fail(format!(
                            "Checked {n} versions. Problems found: {}. To mend a damaged version, delete its folder and download it again.",
                            p.len()
                        ));
                    }
                    problems.try_set(p);
                }
                Err(e) => c.fail(e),
            }
        });
    };
    let turn = move |on: bool| {
        spawn_local(async move {
            let r: Result<(), String> = api::call("set_adtwrap", json!({ "enabled": on })).await;
            if let Err(e) = r {
                c.fail(e);
            }
            c.reload().await;
        });
    };
    let look_for_flaws = move |on: bool| {
        spawn_local(async move {
            let r: Result<(), String> =
                api::call("set_vulnerabilities", json!({ "enabled": on })).await;
            if let Err(e) = r {
                c.fail(e);
            }
            c.reload().await;
        });
    };
    let paint = move |theme: String| {
        spawn_local(async move {
            let r: Result<(), String> = api::call("set_theme", json!({ "theme": theme })).await;
            if let Err(e) = r {
                c.fail(e);
            }
            c.reload().await;
        });
    };
    let look_in = move |source: SourceKind, on: bool| {
        let mut all = set().searched();
        all.retain(|s| *s != source);
        if on {
            all.push(source);
        }
        let only = match all[..] {
            [one] => Some(one),
            _ => None,
        };
        spawn_local(async move {
            let r: Result<(), String> = api::call("set_search", json!({ "only": only })).await;
            match r {
                // What was found before was found elsewhere.
                Ok(()) => c.find.forget(),
                Err(e) => c.fail(e),
            }
            c.reload().await;
        });
    };
    let choose = move |_| {
        spawn_local(async move {
            match api::call::<bool>("choose_adtwrap", json!({})).await {
                Ok(_) => c.reload().await,
                Err(e) => c.fail(e),
            }
        });
    };
    view! {
        <section class="page">
            <h1>"Settings"</h1>
            <p class="hush">"These are yours alone. Others who use the library have their own."</p>

            <h2>"Library folder"</h2>
            <p class="path">{move || set().library.unwrap_or_else(|| "None chosen".into())}</p>
            <div class="actions">
                <button on:click=move |_| choose_library(c)>"Change folder"</button>
                <button disabled=move || c.running(VERIFY) || c.library().is_none() on:click=verify>"Check all files"</button>
                <span class="hush">{move || c.jobs.with(|j| j.get(VERIFY).map(|s| s.text.clone()))}</span>
            </div>
            {move || problems.get().into_iter().map(|p| view! { <p class="bad">{p}</p> }).collect_view()}

            <h2>"Search"</h2>
            <p class="hush">"Where the search looks for applications. A scan still looks for newer versions of everything in the library."</p>
            {SourceKind::ALL.iter().map(|&s| {
                let on = move || set().searched().contains(&s);
                view! {
                    <label class="check">
                        // The last one stays on: a search has to look somewhere.
                        <input type="checkbox" prop:checked=on
                            disabled=move || on() && set().searched().len() == 1
                            on:change=move |e| look_in(s, event_target_checked(&e))/>
                        <span><b>{s.label()}</b>
                            <small class="hush">{match s {
                                SourceKind::Winget => "Microsoft's package source, with the installer itself",
                                SourceKind::Choco => "The Chocolatey community's packages; some need internet to install",
                            }}</small></span>
                    </label>
                }
            }).collect_view()}

            <h2>"Security"</h2>
            <label class="check">
                <input type="checkbox" prop:checked=move || set().vulnerabilities
                    on:change=move |e| look_for_flaws(event_target_checked(&e))/>
                <span><b>"Look for known security flaws"</b>
                    <small class="hush">"Adds a check of the versions in the library against NVD, OSV and CISA"</small></span>
            </label>
            <p class="hush">"A check sends the names of the applications to NVD, and the addresses of their source code with the versions to OSV. Nothing is sent until you start one."</p>

            <h2>"Appearance"</h2>
            <label class="field pick">
                <span class="hush">"Theme"</span>
                <select on:change=move |e| paint(event_target_value(&e))>
                    {[(Theme::System, "System"), (Theme::Light, "Light"), (Theme::Dark, "Dark")].map(|(t, name)| view! {
                        <option value=t.as_str() selected=move || set().theme == t>{name}</option>
                    }).collect_view()}
                </select>
            </label>

            <h2>"Integrations"</h2>
            <label class="check">
                <input type="checkbox" prop:checked=move || set().adtwrap.enabled
                    on:change=move |e| turn(event_target_checked(&e))/>
                <span><b>"adtwrap"</b>
                    <small class="hush">"Make PSAppDeployToolkit packages from versions in the library"</small></span>
            </label>
            <Show when=move || set().adtwrap.enabled>
                <p class="path">{move || set().adtwrap.exe.unwrap_or_else(|| "adtwrap.exe is not chosen yet".into())}</p>
                <button on:click=choose>"Choose adtwrap.exe"</button>
            </Show>
        </section>
    }
}
