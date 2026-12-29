//! Search a source and download what is picked.

use applib_types::{Arch, Hit, Kind, Scope, SourceKind, Wish};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use crate::{Ctx, Icon, Page, api, ctx};

/// How many pictures are asked for at once.
const AT_ONCE: usize = 6;

/// Fetches the pictures of what a search found, from the top, while `wanted` holds.
fn pictures(c: Ctx, hits: &[Hit], wanted: impl Fn() -> bool + Copy + 'static) {
    let mut left: Vec<Hit> = hits.to_vec();
    left.reverse();
    let left = StoredValue::new(left);
    for _ in 0..AT_ONCE {
        spawn_local(async move {
            while wanted()
                && let Some(hit) = left.try_update_value(Vec::pop).flatten()
            {
                let key = hit.key();
                if c.icons.with_untracked(|i| i.contains_key(&key)) {
                    continue;
                }
                let url: Result<Option<String>, String> =
                    api::call("hit_icon", json!({ "hit": hit })).await;
                let url = url.ok().flatten().unwrap_or_default();
                c.icons.update(|i| {
                    // The library's own may have come in the meantime.
                    i.entry(key).or_insert(url);
                });
            }
        });
    }
}

#[component]
pub fn Add() -> impl IntoView {
    let c = ctx();
    let source = RwSignal::new(SourceKind::Winget);
    let query = RwSignal::new(String::new());
    let hits = RwSignal::new(None::<Vec<Hit>>);
    let picked = RwSignal::new(None::<Hit>);
    let busy = RwSignal::new(false);
    // Counts searches, so that a slow answer to an earlier one is not shown.
    let turn = RwSignal::new(0u32);
    let search = move || {
        let q = query.get_untracked();
        if q.trim().is_empty() {
            return;
        }
        turn.update(|t| *t += 1);
        let mine = turn.get_untracked();
        busy.set(true);
        picked.set(None);
        let s = source.get_untracked();
        spawn_local(async move {
            let r = api::call("search", json!({ "source": s, "query": q })).await;
            if turn.try_get_untracked() != Some(mine) {
                return;
            }
            busy.set(false);
            match r {
                Ok(h) => {
                    let h: Vec<Hit> = h;
                    pictures(c, &h, move || turn.try_get_untracked() == Some(mine));
                    hits.set(Some(h));
                }
                Err(e) => {
                    hits.set(None);
                    c.fail(e);
                }
            }
        });
    };
    let have = move |h: &Hit| {
        c.library()
            .is_some_and(|l| l.apps.iter().any(|a| a.app.is(h.source, &h.id)))
    };
    view! {
        <form class="search" on:submit=move |e| { e.prevent_default(); search(); }>
            <fieldset class="pick">
                <legend class="sr">"Source"</legend>
                {SourceKind::ALL.iter().map(|&s| view! {
                    <label>
                        <input type="radio" name="source"
                            prop:checked=move || source.get() == s
                            on:change=move |_| { source.set(s); hits.set(None); search(); }/>
                        <span>{s.label()}</span>
                    </label>
                }).collect_view()}
            </fieldset>
            <input type="search" aria-label="Search for an application" placeholder="Search for an application" autofocus
                prop:value=move || query.get()
                on:input=move |e| query.set(event_target_value(&e))/>
            <button class="main" disabled=move || busy.get()>
                {move || if busy.get() { "Searching…" } else { "Search" }}
            </button>
        </form>
        <div class="split">
            <div class="hits">
                {move || hits.get().map(|all| if all.is_empty() {
                    view! { <p class="hush">{format!("{} has nothing by that name.", source.get().label())}</p> }.into_any()
                } else {
                    all.into_iter().map(|h| {
                        let (me, mine) = (h.clone(), h.clone());
                        view! {
                            <button class="hit"
                                aria-pressed=move || (picked.get().as_ref() == Some(&mine)).to_string()
                                on:click=move |_| picked.set(Some(me.clone()))>
                                <Icon key=h.key() name=h.name.clone()/>
                                <b>{h.name.clone()}</b>
                                <span class="number">{h.version.clone()}</span>
                                <small class="hush">{h.id.clone()}</small>
                                {have(&h).then(|| view! { <small class="have">"In library"</small> })}
                            </button>
                        }
                    }).collect_view().into_any()
                })}
            </div>
            {move || picked.get().map(|hit| view! { <Choose hit/> })}
        </div>
    }
}

/// A list to choose from, where the first entry leaves the choice to the program.
fn choice<T: Copy + PartialEq + Send + Sync + 'static>(
    label: &'static str,
    auto: &'static str,
    all: &'static [T],
    name: fn(T) -> &'static str,
    value: RwSignal<Option<T>>,
) -> impl IntoView {
    view! {
        <label class="field">
            <span>{label}</span>
            <select on:change=move |e| {
                let v = event_target_value(&e);
                value.set(all.iter().copied().find(|a| name(*a) == v));
            }>
                <option value="">{auto}</option>
                {all.iter().map(|&a| view! { <option value=name(a)>{name(a)}</option> }).collect_view()}
            </select>
        </label>
    }
}

#[component]
fn Choose(hit: Hit) -> impl IntoView {
    let c = ctx();
    let versions = RwSignal::new(None::<Vec<String>>);
    let version = RwSignal::new(None::<String>);
    let arch = RwSignal::new(None::<Arch>);
    let kind = RwSignal::new(None::<Kind>);
    let scope = RwSignal::new(None::<Scope>);
    let deps = RwSignal::new(true);
    let (source, id) = (hit.source, hit.id.clone());
    let key = format!("add/{source}/{id}");
    {
        let id = id.clone();
        spawn_local(async move {
            if let Ok(v) = api::call("versions", json!({ "source": source, "id": id })).await {
                versions.try_set(Some(v));
            }
        });
    }
    let (k1, k2) = (key.clone(), key.clone());
    let add = move |_| {
        let wish = Wish {
            version: version.get_untracked(),
            arch: arch.get_untracked(),
            kind: kind.get_untracked(),
            scope: scope.get_untracked(),
            locale: None,
            dependencies: deps.get_untracked(),
        };
        let (key, id) = (key.clone(), id.clone());
        c.start(&key, "Starting");
        spawn_local(async move {
            let r: Result<String, String> = api::call(
                "add",
                json!({ "job": key, "source": source, "id": id, "wish": wish }),
            )
            .await;
            c.end(&key);
            match r {
                Ok(t) => {
                    c.say(t);
                    c.reload().await;
                }
                Err(e) => c.fail(e),
            }
        });
    };
    view! {
        <aside aria-label="Add an application">
            <div class="who">
                <Icon key=hit.key() name=hit.name.clone()/>
                <h2>{hit.name.clone()}</h2>
            </div>
            <p class="hush">{format!("{} · {}", source.label(), hit.id)}</p>
            <label class="field">
                <span>"Version"</span>
                <select on:change=move |e| {
                    let v = event_target_value(&e);
                    version.set((!v.is_empty()).then_some(v));
                }>
                    <option value="">{format!("Newest ({})", hit.version)}</option>
                    {move || versions.get().unwrap_or_default().into_iter()
                        .map(|v| view! { <option value=v.clone()>{v.clone()}</option> }).collect_view()}
                </select>
            </label>
            {(source == SourceKind::Winget).then(|| view! {
                {choice("Architecture", "As this computer", Arch::ALL, Arch::as_str, arch)}
                {choice("Type", "MSI if there is one", Kind::ALL, Kind::as_str, kind)}
                {choice("Installs for", "The whole machine if it can", Scope::ALL, Scope::as_str, scope)}
            })}
            <label class="check">
                <input type="checkbox" prop:checked=move || deps.get()
                    on:change=move |e| deps.set(event_target_checked(&e))/>
                <span>"Download what it needs too"</span>
            </label>
            <div class="actions">
                <button class="main" disabled=move || c.running(&k1) on:click=add>"Download and add"</button>
                <button on:click=move |_| c.page.set(Page::Library)>"Go to library"</button>
            </div>
            <p class="hush" role="status">{move || c.jobs.with(|j| j.get(&k2).cloned())}</p>
        </aside>
    }
}
