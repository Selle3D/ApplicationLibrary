//! The search on the bar: finds applications in every source at once, and downloads what is
//! picked. What it finds lies over the page, which is as it was when the results close.

use applib_types::{Arch, Hit, Kind, Scope, SourceKind, Wish};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use wasm_bindgen::JsCast;

use crate::{Ctx, Doing, Icon, api, ctx};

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

/// What one source has answered: nothing yet, or what it found.
type Answer = Option<Result<Vec<Hit>, String>>;

/// The search, which stays as it is when its results are closed.
#[derive(Clone, Copy)]
pub struct Find {
    /// The results lie over the page.
    pub open: RwSignal<bool>,
    query: RwSignal<String>,
    /// What the answers are about.
    asked: RwSignal<String>,
    winget: RwSignal<Answer>,
    choco: RwSignal<Answer>,
    /// The only source shown.
    only: RwSignal<Option<SourceKind>>,
    picked: RwSignal<Option<Hit>>,
    /// Counts searches, so that a slow answer to an earlier one is not shown.
    turn: RwSignal<u32>,
}

/// The search field's id.
const FIELD: &str = "find";

impl Find {
    pub fn new() -> Find {
        Find {
            open: RwSignal::new(false),
            query: RwSignal::default(),
            asked: RwSignal::default(),
            winget: RwSignal::new(None),
            choco: RwSignal::new(None),
            only: RwSignal::new(None),
            picked: RwSignal::new(None),
            turn: RwSignal::new(0),
        }
    }

    fn answer(self, source: SourceKind) -> RwSignal<Answer> {
        match source {
            SourceKind::Winget => self.winget,
            SourceKind::Choco => self.choco,
        }
    }

    /// Puts the cursor in the search field, with what it holds ready to be written over.
    pub fn focus(self) {
        let field = document().get_element_by_id(FIELD);
        if let Some(f) = field.and_then(|f| f.dyn_into::<leptos::web_sys::HtmlInputElement>().ok())
        {
            let _ = f.focus();
            f.select();
        }
    }

    /// Makes the next search ask anew, whatever it is for.
    pub fn forget(self) {
        self.turn.update(|t| *t += 1);
        self.asked.set(String::new());
    }

    /// Asks the sources chosen in the settings, and shows what each finds as it answers.
    fn search(self, c: Ctx) {
        let q = self.query.get_untracked().trim().to_string();
        if q.is_empty() {
            return;
        }
        self.open.set(true);
        // The same again only opens the results, unless a source failed.
        let same = self.asked.get_untracked() == q;
        let again = untrack(|| c.searched()).into_iter().filter(|s| {
            !same
                || self
                    .answer(*s)
                    .with_untracked(|a| matches!(a, Some(Err(_))))
        });
        let again: Vec<SourceKind> = again.collect();
        if !same {
            self.turn.update(|t| *t += 1);
            self.asked.set(q.clone());
            self.picked.set(None);
            self.only.set(None);
        }
        let mine = self.turn.get_untracked();
        for source in again {
            let (q, answer) = (q.clone(), self.answer(source));
            answer.set(None);
            spawn_local(async move {
                let r: Result<Vec<Hit>, String> =
                    api::call("search", json!({ "source": source, "query": q })).await;
                let current = move || self.turn.get_untracked() == mine;
                if !current() {
                    return;
                }
                if let Ok(hits) = &r {
                    pictures(c, &ranked(hits.clone(), &q), current);
                }
                answer.set(Some(r));
            });
        }
    }
}

/// How well a hit answers the search: the sources list by an order of their own.
fn rank(h: &Hit, query: &str) -> u8 {
    let (name, id) = (h.name.to_lowercase(), h.id.to_lowercase());
    if name == query || id == query {
        0
    } else if name.starts_with(query) {
        1
    } else if name.contains(query) {
        2
    } else if id.contains(query) {
        3
    } else {
        4
    }
}

/// The best first, and otherwise as they came.
fn ranked(mut hits: Vec<Hit>, query: &str) -> Vec<Hit> {
    let query = query.to_lowercase();
    hits.sort_by_cached_key(|h| rank(h, &query));
    hits
}

/// The search field on the bar.
#[component]
pub fn Field() -> impl IntoView {
    let c = ctx();
    let f = c.find;
    view! {
        <form class="find" role="search" on:submit=move |e| { e.prevent_default(); f.search(c); }>
            <input id=FIELD type="search" autocomplete="off" spellcheck="false"
                aria-label="Find an application to add" placeholder="Find an application to add"
                title="Ctrl+K"
                disabled=move || c.library().is_none()
                prop:value=move || f.query.get()
                on:input=move |e| f.query.set(event_target_value(&e))/>
        </form>
    }
}

/// What the search found, over the page that is open.
#[component]
pub fn Results() -> impl IntoView {
    let c = ctx();
    let f = c.find;
    let found = move |s: SourceKind| {
        f.answer(s)
            .with(|a| a.as_ref().map(|r| r.as_ref().map_or(0, Vec::len)))
    };
    let shown = Memo::new(move |_| {
        let mut all = Vec::new();
        for s in c.searched() {
            if f.only.get().is_none_or(|o| o == s) {
                f.answer(s).with(|a| {
                    if let Some(Ok(hits)) = a {
                        all.extend(hits.iter().cloned());
                    }
                });
            }
        }
        ranked(all, &f.asked.get())
    });
    let waiting = move || c.searched().into_iter().any(|s| found(s).is_none());
    let choice = move |source: Option<SourceKind>| {
        let count = move || {
            let all = source.map_or_else(|| c.searched(), |s| vec![s]);
            let counts: Vec<_> = all.into_iter().map(found).collect();
            if counts.iter().all(Option::is_none) {
                "…".to_string()
            } else {
                counts.into_iter().flatten().sum::<usize>().to_string()
            }
        };
        view! {
            <button aria-pressed=move || (f.only.get() == source).to_string()
                on:click=move |_| f.only.set(source)>
                {source.map_or("All", SourceKind::label)}<span>{count}</span>
            </button>
        }
    };
    view! {
        <div class="shade" on:click=move |_| f.open.set(false)></div>
        <section class="results" aria-label="Search results">
            <div class="bar">
                <h2>{move || match c.searched()[..] {
                    [one] => format!("Results for “{}” in {}", f.asked.get(), one.label()),
                    _ => format!("Results for “{}”", f.asked.get()),
                }}</h2>
                <Show when=move || { c.searched().len() > 1 }>
                    <div class="seg" role="group" aria-label="Source">
                        {choice(None)}
                        {c.searched().into_iter().map(|s| choice(Some(s))).collect_view()}
                    </div>
                </Show>
                <button class="plain" title="Esc" on:click=move |_| f.open.set(false)>"Close"</button>
            </div>
            <div class="split">
                <div class="hits">
                    {move || c.searched().into_iter().map(|s| move || f.answer(s).with(|a| match a {
                        None => Some(view! { <p class="hush note">{format!("Searching {}…", s.label())}</p> }.into_any()),
                        Some(Err(e)) => Some(view! { <p class="bad note">{format!("{}: {e}", s.label())}</p> }.into_any()),
                        Some(Ok(_)) => None,
                    })).collect_view()}
                    <Show when=move || !waiting() && shown.with(Vec::is_empty)>
                        <p class="hush note">"Nothing by that name was found."</p>
                    </Show>
                    <For each=move || shown.get() key=Hit::key let:h>
                        <Row h/>
                    </For>
                </div>
                {move || f.picked.get().map(|hit| view! { <Choose hit/> })}
            </div>
        </section>
    }
}

/// The versions the library has of what was found; nothing when it does not have it.
fn held(c: Ctx, h: &Hit) -> Option<Vec<String>> {
    let library = c.library()?;
    let a = library.apps.iter().find(|a| a.app.is(h.source, &h.id))?;
    let mut all: Vec<String> = Vec::new();
    for h in a.variants.iter().flat_map(|v| &v.held) {
        if !all.contains(&h.media.version) {
            all.push(h.media.version.clone());
        }
    }
    Some(all)
}

#[component]
fn Row(h: Hit) -> impl IntoView {
    let c = ctx();
    let picked = c.find.picked;
    let (me, mine, had) = (h.clone(), h.clone(), h.clone());
    let have = Memo::new(move |_| held(c, &had).is_some());
    view! {
        <button class="hit"
            aria-pressed=move || picked.with(|p| p.as_ref() == Some(&mine)).to_string()
            on:click=move |_| picked.set(Some(me.clone()))>
            <Icon key=h.key() name=h.name.clone()/>
            <b>{h.name.clone()}</b>
            <span class="number">{h.version.clone()}</span>
            <small class="hush">{h.id.clone()}</small>
            <small class="hush from">
                {move || have.get().then(|| view! { <span class="have">"In library"</span> " · " })}
                {h.source.label()}
            </small>
        </button>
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
    let (source, id, name) = (hit.source, hit.id.clone(), hit.name.clone());
    let had = hit.clone();
    let have = Memo::new(move |_| held(c, &had));
    // One that is kept already is opened, unless another kind of it is wanted too.
    let more = RwSignal::new(false);
    let form = move || more.get() || have.with(Option::is_none);
    let there = hit.id.clone();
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
        c.fetching(&key, &name);
        spawn_local(async move {
            let r: Result<(String, bool), String> = api::call(
                "add",
                json!({ "job": key, "source": source, "id": id, "wish": wish }),
            )
            .await;
            c.end(&key);
            match r {
                Ok((text, needs)) => {
                    more.try_set(false);
                    c.kept(text, needs);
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
            {move || have.get().map(|versions| {
                let id = there.clone();
                view! {
                    <p>{if versions.is_empty() {
                        "In the library, without any version.".to_string()
                    } else {
                        format!("In the library: {}", versions.join(", "))
                    }}</p>
                    <div class="actions">
                        <button class="main" on:click=move |_| c.show(source, &id)>"Open in library"</button>
                        {(source == SourceKind::Winget && !more.get()).then(|| view! {
                            <button on:click=move |_| more.set(true)>"Add another kind"</button>
                        })}
                    </div>
                }
            })}
            <div hidden=move || !form()>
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
                </div>
            </div>
            <Doing job=k2/>
        </aside>
    }
}
