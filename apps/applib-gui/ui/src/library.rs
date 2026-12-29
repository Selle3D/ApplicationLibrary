//! The library: a shelf for every application, with its versions as spines and the one that
//! is missing as an empty place.

use applib_types::{AppView, Held, Role, SourceKind, Status, VariantView};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use crate::{Ctx, Icon, Page, Selected, api, ctx, job, size, when};

/// How many versions stand on a shelf before the rest are folded away.
const ON_SHELF: usize = 6;

#[component]
pub fn Library() -> impl IntoView {
    let c = ctx();
    let filter = RwSignal::new(String::new());
    let shown = move || {
        let f = filter.get().to_lowercase();
        let mut apps = c.library().map(|l| l.apps).unwrap_or_default();
        apps.retain(|a| {
            [&a.app.name, &a.app.vendor, &a.app.id]
                .iter()
                .any(|t| t.to_lowercase().contains(&f))
        });
        apps
    };
    let empty = move || c.library().is_none_or(|l| l.apps.is_empty());
    view! {
        <Show when=move || !empty() fallback=move || view! {
            <section class="welcome">
                <h1>"The library is empty"</h1>
                <p>"Add an application and its installer is downloaded here. After that, a scan tells when a newer version is out."</p>
                <button class="main" on:click=move |_| c.page.set(Page::Add)>"Add an application"</button>
            </section>
        }>
            <div class="split">
                <div class="shelves">
                    <input
                        type="search"
                        aria-label="Filter the library"
                        placeholder="Filter by name, vendor or id"
                        prop:value=move || filter.get()
                        on:input=move |e| filter.set(event_target_value(&e))
                    />
                    <Problems/>
                    {move || shown().into_iter().map(|a| view! { <Row a/> }).collect_view()}
                    {move || (shown().is_empty() && !empty())
                        .then(|| view! { <p class="hush">"Nothing matches the filter."</p> })}
                </div>
                <Details/>
            </div>
        </Show>
    }
}

#[component]
fn Problems() -> impl IntoView {
    let c = ctx();
    move || {
        let p = c.library().map(|l| l.problems).unwrap_or_default();
        (!p.is_empty()).then(|| {
            view! {
                <div class="warn">
                    <strong>"Some records in the library could not be read"</strong>
                    {p.into_iter().map(|p| view! { <p>{p}</p> }).collect_view()}
                </div>
            }
        })
    }
}

#[component]
fn Row(a: AppView) -> impl IntoView {
    let app = a.app;
    view! {
        <article class="app">
            <div class="who">
                <Icon key=app.key() name=app.name.clone()/>
                <div>
                    <h2>{app.name.clone()}</h2>
                    <p class="hush">{app.vendor.clone()}</p>
                </div>
            </div>
            <div class="variants">
                {a.variants
                    .into_iter()
                    .map(|v| view! { <Shelf source=app.source id=app.id.clone() v/> })
                    .collect_view()}
            </div>
        </article>
    }
}

#[component]
fn Shelf(source: SourceKind, id: String, v: VariantView) -> impl IntoView {
    let c = ctx();
    let more = v.held.len().saturating_sub(ON_SHELF);
    let label = if source == SourceKind::Choco {
        source.label().to_string()
    } else {
        format!("{} {}", source.label(), v.variant.label())
    };
    let slot = (v.status == Status::Update)
        .then(|| v.latest.clone())
        .flatten()
        .map(|latest| {
            let key = job(source, &id, &v.variant, &latest);
            let (k1, k2, k3) = (key.clone(), key.clone(), key);
            let (id, variant, version) = (id.clone(), v.variant.clone(), latest.clone());
            view! {
                <button
                    class="slot"
                    class:busy=move || c.running(&k1)
                    title=format!("Download {latest}")
                    disabled=move || c.running(&k2)
                    on:click=move |_| {
                        let (id, variant, version) = (id.clone(), variant.clone(), version.clone());
                        spawn_local(async move {
                            if c.download(source, &id, &variant, &version).await {
                                c.say(format!("{id} {version} is in the library"));
                            } else if let Some(e) =
                                c.failed.with_untracked(|f| f.get(&job(source, &id, &variant, &version)).cloned())
                            {
                                c.fail(e);
                            }
                        });
                    }
                >
                    <b>{latest.clone()}</b>
                    <small>{move || c.jobs.with(|j| j.get(&k3).cloned()).unwrap_or_else(|| "Download".into())}</small>
                </button>
            }
        });
    let status = match v.status {
        Status::Failed | Status::NotFound => Some(view! {
            <p class="bad">
                {v.reason.clone().unwrap_or_else(|| v.status.label().into())}
            </p>
        }),
        _ => None,
    };
    view! {
        <div class="variant">
            <p class="hush">{label}</p>
            <div class="shelf">
                {slot}
                {v.held
                    .into_iter()
                    .take(ON_SHELF)
                    .map(|h| view! { <Spine source id=id.clone() h/> })
                    .collect_view()}
                {(more > 0).then(|| view! { <span class="hush more">{format!("and {more} older")}</span> })}
            </div>
            {status}
        </div>
    }
}

#[component]
fn Spine(source: SourceKind, id: String, h: Held) -> impl IntoView {
    let c = ctx();
    let me = Selected {
        source,
        id,
        folder: h.folder,
    };
    let mine = me.clone();
    let online = !h.media.needs_internet.is_empty();
    view! {
        <button
            class="spine"
            class:online=online
            aria-pressed=move || (c.selected.get().as_ref() == Some(&mine)).to_string()
            on:click=move |_| c.selected.update(|s| {
                *s = if s.as_ref() == Some(&me) { None } else { Some(me.clone()) };
            })
        >
            <b>{h.media.version.clone()}</b>
            <small>{if online { "Needs internet".into() } else { size(h.media.size()) }}</small>
        </button>
    }
}

/// The version picked on a shelf.
#[component]
fn Details() -> impl IntoView {
    let c = ctx();
    move || {
        let s = c.selected.get()?;
        let a = c
            .library()?
            .apps
            .into_iter()
            .find(|a| a.app.is(s.source, &s.id))?;
        let v = a
            .variants
            .iter()
            .find(|v| v.held.iter().any(|h| h.folder == s.folder))?
            .clone();
        let h = v.held.iter().find(|h| h.folder == s.folder)?.clone();
        let m = h.media;
        let folder = h.folder.clone();
        let adtwrap = c
            .state
            .with(|s| s.as_ref().is_some_and(|s| s.settings.adtwrap.enabled));
        let package = adtwrap.then(|| view! { <Package s=s.clone() has=m.installer().is_some()/> });
        let list = |title: &'static str, items: Vec<String>| {
            (!items.is_empty()).then(|| {
                view! {
                    <h3>{title}</h3>
                    {items.into_iter().map(|t| view! { <p>{t}</p> }).collect_view()}
                }
            })
        };
        Some(view! {
            <aside aria-label="Version details">
                <button class="plain close" on:click=move |_| c.selected.set(None)>"Close"</button>
                <div class="who">
                    <Icon key=a.app.key() name=a.app.name.clone()/>
                    <h2>{a.app.name.clone()}</h2>
                </div>
                <p class="version">{m.version.clone()}</p>
                <p class="hush">{format!("{} · {} · {}", m.source.label(), m.id, m.variant.label())}</p>
                <div class="actions">
                    <button class="main" on:click=move |_| {
                        let folder = folder.clone();
                        spawn_local(async move {
                            let r: Result<(), String> = api::call("open_folder", json!({ "folder": folder })).await;
                            if let Err(e) = r { c.fail(e) }
                        });
                    }>"Open folder"</button>
                    {package}
                </div>
                {list("Needs internet to install", m.needs_internet.clone())}
                {list("Good to know", m.notes.clone())}
                <h3>"Files"</h3>
                <ul class="files">
                    {m.files.iter().map(|f| view! {
                        <li>
                            <span title=format!("SHA-256 {}", f.sha256)>{f.path.clone()}</span>
                            <small class="hush">
                                {match f.role {
                                    Role::Installer => "installer",
                                    Role::Manifest => "winget manifest",
                                    Role::Package => "package",
                                    Role::Dependency => "dependency",
                                }}
                                " · " {size(f.size)}
                            </small>
                        </li>
                    }).collect_view()}
                </ul>
                <p class="hush">{format!("Downloaded {} by {}", when(&m.downloaded_at), m.downloaded_by)}</p>
                <Other source=s.source id=s.id.clone() v/>
                <Remove source=s.source id=s.id.clone() name=a.app.name/>
            </aside>
        })
    }
}

#[component]
fn Package(s: Selected, has: bool) -> impl IntoView {
    let c = ctx();
    let busy = RwSignal::new(false);
    view! {
        <button
            disabled=move || busy.get() || !has
            title=(!has).then_some("This version has no installer file of its own to wrap")
            on:click=move |_| {
                let s = s.clone();
                busy.set(true);
                spawn_local(async move {
                    let r: Result<String, String> = api::call(
                        "create_package",
                        json!({ "source": s.source, "id": s.id, "folder": s.folder }),
                    ).await;
                    busy.set(false);
                    match r {
                        // The rest tells where each value came from; adtwrap shows that itself.
                        Ok(t) => c.say(format!("adtwrap: {}", t.lines().next().unwrap_or("done"))),
                        Err(e) => c.fail(e),
                    }
                });
            }
        >
            {move || if busy.get() { "Creating package…" } else { "Create adtwrap package" }}
        </button>
    }
}

/// Another version of the same variant.
#[component]
fn Other(source: SourceKind, id: String, v: VariantView) -> impl IntoView {
    let c = ctx();
    let versions = RwSignal::new(None::<Vec<String>>);
    let pick = RwSignal::new(String::new());
    let held: Vec<String> = v.held.iter().map(|h| h.media.version.clone()).collect();
    let (id1, variant) = (id.clone(), v.variant);
    let load = move |_| {
        let (id, held) = (id1.clone(), held.clone());
        spawn_local(async move {
            match api::call::<Vec<String>>("versions", json!({ "source": source, "id": id })).await
            {
                Ok(mut all) => {
                    all.retain(|v| !held.contains(v));
                    pick.set(all.first().cloned().unwrap_or_default());
                    versions.set(Some(all));
                }
                Err(e) => c.fail(e),
            }
        });
    };
    let get = StoredValue::new(move || {
        let (id, variant, version) = (id.clone(), variant.clone(), pick.get_untracked());
        spawn_local(async move {
            c.say(format!("Downloading {id} {version}"));
            if c.download(source, &id, &variant, &version).await {
                c.say(format!("{id} {version} is in the library"));
            } else if let Some(e) = c
                .failed
                .with_untracked(|f| f.get(&job(source, &id, &variant, &version)).cloned())
            {
                c.fail(e);
            }
        });
    });
    view! {
        <h3>"Other versions"</h3>
        {move || match versions.get() {
            None => view! { <button on:click=load.clone()>"Show other versions"</button> }.into_any(),
            Some(all) if all.is_empty() => view! { <p>"Every version the source lists is here."</p> }.into_any(),
            Some(all) => view! {
                <div class="actions">
                    <select aria-label="Version" on:change=move |e| pick.set(event_target_value(&e))>
                        {all.into_iter().map(|v| view! { <option value=v.clone()>{v.clone()}</option> }).collect_view()}
                    </select>
                    <button on:click=move |_| get.with_value(|g| g())>"Download"</button>
                </div>
            }.into_any(),
        }}
    }
}

#[component]
fn Remove(source: SourceKind, id: String, name: String) -> impl IntoView {
    let c = ctx();
    let asked = RwSignal::new(false);
    let untrack = move |c: Ctx, id: String, name: String| {
        spawn_local(async move {
            let r: Result<(), String> =
                api::call("untrack", json!({ "source": source, "id": id })).await;
            match r {
                Ok(()) => {
                    c.selected.set(None);
                    c.say(format!(
                        "{name} is no longer in the library. Its files are still in the folder."
                    ));
                    c.reload().await;
                }
                Err(e) => c.fail(e),
            }
        });
    };
    view! {
        <h3>"Remove"</h3>
        {move || if asked.get() {
            let (id, name) = (id.clone(), name.clone());
            view! {
                <p>"It disappears from the library for everyone who uses it. The files stay in the folder."</p>
                <div class="actions">
                    <button class="danger" on:click=move |_| untrack(c, id.clone(), name.clone())>"Remove from library"</button>
                    <button on:click=move |_| asked.set(false)>"Cancel"</button>
                </div>
            }.into_any()
        } else {
            view! { <button on:click=move |_| asked.set(true)>"Remove from library…"</button> }.into_any()
        }}
    }
}
