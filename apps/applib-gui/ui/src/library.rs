//! The library: a table of its applications, and a page for each with its versions and what
//! is known of them.

use applib_types::flaws::{AppFlaws, Verdict};
use applib_types::{AppView, Held, Info, Media, Packaged, Role, SourceKind, Status, VariantView};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use crate::security::{self, CheckAll, Flaws, Mark};
use crate::table::Heading;
use crate::{Ctx, Doing, Icon, api, ctx, job, size, when};

#[component]
pub fn Library() -> impl IntoView {
    let c = ctx();
    let empty = move || c.library().is_none_or(|l| l.apps.is_empty());
    // Only what is on the open page counts, so that it stays as it is while others change.
    let open = Memo::new(move |_| {
        let s = c.selected.get()?;
        let apps = c.library()?.apps;
        apps.into_iter().find(|a| a.app.is(s.source, &s.id))
    });
    view! {
        <Show when=move || !empty() fallback=move || view! {
            <section class="welcome">
                <h1>"The library is empty"</h1>
                <p>"Find an application in the field above, and its installer is downloaded here. After that, a scan tells when a newer version is out."</p>
                <button class="main" on:click=move |_| c.find.focus()>"Add an application"</button>
            </section>
        }>
            {move || match open.get() {
                Some(a) => view! { <Application a/> }.into_any(),
                None => view! { <List/> }.into_any(),
            }}
        </Show>
    }
}

/// What the list can be sorted by.
#[derive(Clone, Copy, PartialEq)]
enum Column {
    Name,
    Id,
    Versions,
    Size,
    Status,
    Security,
    Downloaded,
    Source,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Line {
    key: String,
    source: SourceKind,
    id: String,
    name: String,
    vendor: String,
    installers: String,
    newest: String,
    versions: usize,
    size: u64,
    status: Status,
    /// The newest version of a variant cannot be installed from what is here alone.
    needs_internet: bool,
    security: Verdict,
    /// Older versions with known flaws, and whether one is used in attacks.
    older: (usize, bool),
    downloaded: String,
}

impl Line {
    fn of(a: AppView) -> Line {
        let held = || a.variants.iter().flat_map(|v| &v.held);
        let last = held().max_by_key(|h| &h.media.downloaded_at);
        let newest = a.variants.iter().filter_map(|v| v.held.first());
        let newest = newest
            .max_by(|a, b| applib_types::version::compare(&a.media.version, &b.media.version));
        let installers: Vec<_> = a.variants.iter().map(|v| v.variant.label()).collect();
        Line {
            key: a.app.key(),
            source: a.app.source,
            installers: installers.join(", "),
            newest: newest.map_or("none".into(), |h| h.media.version.clone()),
            versions: held().count(),
            size: held().map(|h| h.media.size()).sum(),
            status: overall(&a.variants),
            security: security::newest(&a),
            older: security::older(&a),
            needs_internet: a
                .variants
                .iter()
                .filter_map(|v| v.held.first())
                .any(|h| !h.media.needs_internet.is_empty()),
            downloaded: last.map_or(String::new(), |h| when(&h.media.downloaded_at)),
            id: a.app.id,
            name: a.app.name,
            vendor: a.app.vendor,
        }
    }

    fn matches(&self, text: &str) -> bool {
        [&self.name, &self.vendor, &self.id]
            .iter()
            .any(|t| t.to_lowercase().contains(text))
    }
}

/// Where a status stands among others: what there is something to do about comes first.
fn rank(s: Status) -> u8 {
    match s {
        Status::Update => 0,
        Status::Failed => 1,
        Status::NotFound => 2,
        Status::Unknown => 3,
        Status::UpToDate => 4,
    }
}

fn overall(variants: &[VariantView]) -> Status {
    let all = variants.iter().map(|v| v.status);
    all.min_by_key(|s| rank(*s)).unwrap_or(Status::Unknown)
}

#[component]
fn List() -> impl IntoView {
    let c = ctx();
    let sort = RwSignal::new((Column::Name, false));
    let all = Memo::new(move |_| -> Vec<Line> {
        let apps = c.library().map(|l| l.apps).unwrap_or_default();
        apps.into_iter().map(Line::of).collect()
    });
    let filter = RwSignal::new(String::new());
    let lines = Memo::new(move |_| {
        let text = filter.get().trim().to_lowercase();
        let mut list = all.get();
        list.retain(|l| l.matches(&text));
        list.sort_by_cached_key(|l| l.name.to_lowercase());
        let (by, last_first) = sort.get();
        match by {
            Column::Name => {}
            Column::Id => list.sort_by_cached_key(|l| l.id.to_lowercase()),
            Column::Versions => list.sort_by_key(|l| l.versions),
            Column::Size => list.sort_by_key(|l| l.size),
            Column::Status => list.sort_by_key(|l| rank(l.status)),
            Column::Security => {
                // A flawed older version comes after a flawed newest one, and before the rest.
                list.sort_by_key(|l| {
                    let own = l.security.rank();
                    let rest = own > 2 && l.older.0 == 0;
                    (rest, own, std::cmp::Reverse((l.older.1, l.older.0)))
                });
            }
            Column::Downloaded => list.sort_by(|a, b| a.downloaded.cmp(&b.downloaded)),
            Column::Source => list.sort_by_key(|l| l.source.label().to_lowercase()),
        }
        if last_first {
            list.reverse();
        }
        list
    });
    let total = move || {
        let (n, bytes) = all.with(|l| (l.len(), l.iter().map(|l| l.size).sum()));
        let apps = if n == 1 {
            "application"
        } else {
            "applications"
        };
        format!("{n} {apps}, {}", size(bytes))
    };
    view! {
        <section class="page wide">
            <h1>"Library"</h1>
            <p class="hush">{total}</p>
            <Problems/>
            <div class="actions">
                <input type="search" placeholder="Filter by name, vendor or id" aria-label="Filter the library"
                    prop:value=move || filter.get()
                    on:input=move |e| filter.set(event_target_value(&e))/>
                <CheckAll/>
            </div>
            <div class="table">
                <table class="open">
                    <thead><tr>
                        <Heading sort by=Column::Name text="Application"/>
                        <Heading sort by=Column::Id text="Package ID"/>
                        <th>"Installer"</th>
                        <th>"Newest here"</th>
                        <Heading sort by=Column::Versions text="Versions" last=true/>
                        <Heading sort by=Column::Size text="Size" last=true/>
                        <Heading sort by=Column::Status text="Status"/>
                        <Show when=move || security::on(c)><Heading sort by=Column::Security text="Security"/></Show>
                        <Heading sort by=Column::Downloaded text="Downloaded" last=true/>
                        <Heading sort by=Column::Source text="Source"/>
                    </tr></thead>
                    <tbody>
                        <For each=move || lines.get() key=Line::clone let:l>
                            {
                                let (source, id) = (l.source, l.id.clone());
                                let bad = matches!(l.status, Status::Failed | Status::NotFound);
                                view! {
                                    // The button inside is for the keyboard; its click ends up here too.
                                    <tr on:click=move |_| c.show(source, &id)>
                                        <td class="name"><div>
                                            <Icon key=l.key.clone() name=l.name.clone()/>
                                            <span>
                                                <button class="link">{l.name.clone()}</button>
                                                <small class="hush">{l.vendor.clone()}</small>
                                            </span>
                                        </div></td>
                                        <td class="id">{l.id.clone()}</td>
                                        <td>{l.installers.clone()}</td>
                                        <td class="number">{l.newest.clone()}</td>
                                        <td class="number">{l.versions}</td>
                                        <td class="number">{size(l.size)}</td>
                                        <td class="status"><span class:bad=bad class:hush=!bad && l.status != Status::Update>{l.status.label()}</span>
                                            {l.needs_internet.then(|| view! {
                                                <small class="online" title="Its installer, or something it needs, is not in the library">"Needs internet"</small>
                                            })}
                                        </td>
                                        {security::on(c).then(|| view! { <td class="status"><Mark verdict=l.security.clone()/>
                                            {(l.older.0 > 0).then(|| view! {
                                                <small class="bad">{match l.older {
                                                    (n, true) => format!("Older versions with flaws: {n}, used in attacks"),
                                                    (n, false) => format!("Older versions with flaws: {n}"),
                                                }}</small>
                                            })}</td> })}
                                        <td class="number">{l.downloaded.clone()}</td>
                                        <td>{l.source.label()}</td>
                                    </tr>
                                }
                            }
                        </For>
                        <Show when=move || lines.with(Vec::is_empty)>
                            <tr><td colspan="10">"Nothing matches the filter."</td></tr>
                        </Show>
                    </tbody>
                </table>
            </div>
        </section>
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

/// One application: its versions, and all that is known of the one picked.
#[component]
fn Application(a: AppView) -> impl IntoView {
    let c = ctx();
    let app = a.app;
    let source = app.source;
    let held: Vec<Held> = a.variants.iter().flat_map(|v| v.held.clone()).collect();
    // The newest until another is picked.
    let folder = RwSignal::new(held.first().map(|h| h.folder.clone()));
    let info = RwSignal::new(None::<Info>);
    Effect::new(move |_| {
        info.set(None);
        let Some(f) = folder.get() else { return };
        spawn_local(async move {
            let r: Result<Option<Info>, String> =
                api::call("info", json!({ "source": source, "folder": f })).await;
            // Another may have been picked in the meantime.
            if folder.try_get_untracked().flatten().as_ref() == Some(&f)
                && let Ok(i) = r
            {
                info.set(i);
            }
        });
    });
    let id = app.id.clone();
    let (flaws, known) = (a.flaws.clone(), a.flaws);
    let details = move || {
        let f = folder.get()?;
        let h = held.iter().find(|h| h.folder == f)?.clone();
        Some(view! { <Version source id=id.clone() h info flaws=flaws.clone()/> })
    };
    view! {
        <section class="page wide">
            <button class="back" on:click=move |_| c.selected.set(None)>"← All applications"</button>
            <div class="head">
                <Icon key=app.key() name=app.name.clone()/>
                <div>
                    <h1>{app.name.clone()}</h1>
                    <p class="hush">{format!("{} · {} · {}", app.vendor, source.label(), app.id)}</p>
                </div>
            </div>
            {move || info.with(|i| i.as_ref().and_then(|i| i.description.clone()))
                .map(|d| view! { <Long text=d/> })}

            {a.variants.into_iter().map(|v| view! { <Versions source id=app.id.clone() v folder flaws=known.clone()/> }).collect_view()}
            {details}

            <h2>"Remove"</h2>
            <Remove source id=app.id.clone() name=app.name.clone()/>
        </section>
    }
}

/// A text that may be long: its start, and the rest when asked for.
#[component]
fn Long(text: String) -> impl IntoView {
    const SHORT: usize = 420;
    let whole = RwSignal::new(false);
    let start: Option<String> = (text.chars().count() > SHORT + 80).then(|| {
        let cut: String = text.chars().take(SHORT).collect();
        let end = cut.rfind(char::is_whitespace).unwrap_or(cut.len());
        format!("{}…", cut[..end].trim_end())
    });
    let more = start.is_some();
    view! {
        <p class="long">{move || match &start {
            Some(s) if !whole.get() => s.clone(),
            _ => text.clone(),
        }}</p>
        {more.then(|| view! {
            <button class="plain" on:click=move |_| whole.update(|w| *w = !*w)>
                {move || if whole.get() { "Show less" } else { "Show all" }}
            </button>
        })}
    }
}

/// The versions kept of a variant, under the one that is out and not kept yet.
#[component]
fn Versions(
    source: SourceKind,
    id: String,
    v: VariantView,
    folder: RwSignal<Option<String>>,
    flaws: Option<AppFlaws>,
) -> impl IntoView {
    let c = ctx();
    let checks = security::on(c);
    let title = match source {
        SourceKind::Choco => "Versions".to_string(),
        SourceKind::Winget => format!("Versions, {}", v.variant.label()),
    };
    let offer = (v.status == Status::Update)
        .then(|| v.latest.clone())
        .flatten()
        .map(|latest| {
            let key = job(source, &id, &v.variant, &latest);
            let (k1, k2) = (key.clone(), key);
            let busy = {
                let k = k1.clone();
                Memo::new(move |_| c.running(&k))
            };
            let (id, variant, version) = (id.clone(), v.variant.clone(), latest.clone());
            let released = v.released.clone();
            view! {
                <tr class="offer">
                    <td><span class="number new">{latest}</span></td>
                    <td colspan="4">{move || if busy.get() {
                        view! { <Doing job=k1.clone()/> }.into_any()
                    } else {
                        view! { {match &released {
                            Some(d) => format!("Not in the library. Released {d}"),
                            None => "Not in the library".into(),
                        }} }.into_any()
                    }}</td>
                    <td><button class="main" disabled=move || c.running(&k2) on:click=move |_| {
                        let (id, variant, version) = (id.clone(), variant.clone(), version.clone());
                        spawn_local(async move {
                            c.get(source, &id, &variant, &version).await;
                        });
                    }>"Download"</button></td>
                    {checks.then(|| view! { <td></td> })}
                </tr>
            }
        });
    let bad = matches!(v.status, Status::Failed | Status::NotFound).then(|| {
        let why = v.reason.clone().unwrap_or_else(|| v.status.label().into());
        view! { <p class="bad">{format!("Last scan: {why}")}</p> }
    });
    let rows = v
        .held
        .iter()
        .map(|h| {
            let (m, f) = (h.media.clone(), h.folder.clone());
            let (f1, f2) = (f.clone(), f.clone());
            let online = !m.needs_internet.is_empty();
            let verdict = checks.then(|| {
                let known = flaws.as_ref();
                known.map_or(Verdict::NotChecked, |k| k.verdict(&m.version))
            });
            view! {
                <tr on:click=move |_| folder.set(Some(f.clone()))
                    class:picked=move || folder.with(|p| p.as_ref() == Some(&f1))>
                    <td><button class="link number" aria-pressed=move || folder.with(|p| p.as_ref() == Some(&f2)).to_string()>
                        {m.version.clone()}
                    </button></td>
                    <td class="id">{m.installer().map_or("–".to_string(), |f| f.path.clone())}</td>
                    <td class="number">{size(m.size())}</td>
                    <td class="number">{when(&m.downloaded_at)}</td>
                    <td>{m.downloaded_by.clone()}</td>
                    <td class:bad=online>{if online { "Needs internet" } else { "Complete" }}</td>
                    {verdict.map(|verdict| view! { <td><Mark verdict/></td> })}
                </tr>
            }
        })
        .collect_view();
    view! {
        <h2>{title}</h2>
        {bad}
        <div class="table">
            <table class="open">
                <thead><tr>
                    <th>"Version"</th><th>"Installer file"</th><th>"Size"</th>
                    <th>"Downloaded"</th><th>"By"</th><th>"Files"</th>
                    {checks.then(|| view! { <th>"Security"</th> })}
                </tr></thead>
                <tbody>{offer}{rows}</tbody>
            </table>
        </div>
        <Other source id v/>
    }
}

/// All that is known of one version: from its record, and from the source's description.
#[component]
fn Version(
    source: SourceKind,
    id: String,
    h: Held,
    info: RwSignal<Option<Info>>,
    flaws: Option<AppFlaws>,
) -> impl IntoView {
    let c = ctx();
    let m: Media = h.media;
    let security = security::on(c).then(|| {
        view! { <Flaws source id=id.clone() version=m.version.clone() known=flaws/> }
    });
    let folder = h.folder.clone();
    let adtwrap = c
        .state
        .with_untracked(|s| s.as_ref().is_some_and(|s| s.settings.adtwrap.enabled));
    let package = adtwrap.then(|| {
        let has = m.installer().is_some();
        view! { <Package source id folder=h.folder.clone() has/> }
    });
    let list = |title: &'static str, items: Vec<String>| {
        (!items.is_empty()).then(|| {
            view! {
                <div class="card">
                    <h3>{title}</h3>
                    {items.into_iter().map(|t| view! { <p>{t}</p> }).collect_view()}
                </div>
            }
        })
    };
    let files = m
        .files
        .iter()
        .map(|f| {
            let role = match f.role {
                Role::Installer => "Installer",
                Role::Manifest => "winget manifest",
                Role::Package => "Package",
                Role::Dependency => "Dependency",
            };
            view! {
                <tr>
                    <td class="path">{f.path.clone()}</td>
                    <td>{role}</td>
                    <td class="number">{size(f.size)}</td>
                    <td class="path hush">{f.sha256.clone()}</td>
                </tr>
            }
        })
        .collect_view();
    let from = m
        .installer()
        .or(m.files.first())
        .and_then(|f| f.url.clone());
    let from = from.map(|url| view! { <p class="path hush">"Downloaded from " <Link url/></p> });
    view! {
        <h2>{format!("Version {}", m.version)}</h2>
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
        <div class="cards">
            {list("Needs internet to install", m.needs_internet.clone())}
            {list("Good to know", m.notes.clone())}
            {move || info.get().map(|i| {
                let notes = i.release_notes.map(|text| view! {
                    <div class="card"><h3>"Release notes"</h3><Long text/></div>
                });
                let sections = i.sections.into_iter().map(|s| view! {
                    <div class="card">
                        <h3>{s.title}</h3>
                        <dl>{s.facts.into_iter().map(|(name, value)| view! {
                            <dt>{name}</dt>
                            <dd>{if value.starts_with("https://") || value.starts_with("http://") {
                                view! { <Link url=value/> }.into_any()
                            } else {
                                view! { {value} }.into_any()
                            }}</dd>
                        }).collect_view()}</dl>
                    </div>
                }).collect_view();
                view! { {sections}{notes} }
            })}
        </div>
        {security}
        <h2>"Files"</h2>
        <div class="table">
            <table>
                <thead><tr><th>"File"</th><th>"What"</th><th>"Size"</th><th>"SHA-256"</th></tr></thead>
                <tbody>{files}</tbody>
            </table>
        </div>
        {from}
    }
}

/// A web address that opens in the user's own browser.
#[component]
pub fn Link(url: String, #[prop(optional)] text: Option<String>) -> impl IntoView {
    let c = ctx();
    let to = url.clone();
    view! {
        <button class="url" on:click=move |_| {
            let url = to.clone();
            spawn_local(async move {
                let r: Result<(), String> = api::call("open_link", json!({ "url": url })).await;
                if let Err(e) = r { c.fail(e) }
            });
        }>{text.unwrap_or(url)}</button>
    }
}

#[component]
fn Package(source: SourceKind, id: String, folder: String, has: bool) -> impl IntoView {
    let c = ctx();
    let busy = RwSignal::new(false);
    view! {
        <button
            disabled=move || busy.get() || !has
            title=(!has).then_some("This version has no installer file of its own to wrap")
            on:click=move |_| {
                let (id, folder) = (id.clone(), folder.clone());
                busy.set(true);
                spawn_local(async move {
                    let r: Result<Packaged, String> = api::call(
                        "create_package",
                        json!({ "source": source, "id": id, "folder": folder }),
                    ).await;
                    busy.set(false);
                    match r {
                        // The rest tells where each value came from; adtwrap shows that itself.
                        Ok(p) => c.kept(format!("adtwrap: {}", p.summary()), !p.left.is_empty()),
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
    let doing = {
        let (id, variant) = (id.clone(), variant.clone());
        Signal::derive(move || job(source, &id, &variant, &pick.get()))
    };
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
            c.get(source, &id, &variant, &version).await;
        });
    });
    view! {
        {move || match versions.get() {
            None => view! { <button on:click=load.clone()>"Show other versions"</button> }.into_any(),
            Some(all) if all.is_empty() => view! { <p>"Every version the source lists is here."</p> }.into_any(),
            Some(all) => view! {
                <div class="actions">
                    <select aria-label="Version" on:change=move |e| pick.set(event_target_value(&e))>
                        {all.into_iter().map(|v| view! { <option value=v.clone()>{v.clone()}</option> }).collect_view()}
                    </select>
                    <button disabled=move || c.running(&doing.get()) on:click=move |_| get.with_value(|g| g())>"Download"</button>
                </div>
                <Doing job=doing/>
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
