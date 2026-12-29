//! What the last scan found, and downloading what is ticked.

use std::collections::HashSet;

use applib_types::{App, SourceKind, Status, Variant, VariantView};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::{Page, SCAN, ctx, job, when};

/// What the list can be sorted by.
#[derive(Clone, Copy, PartialEq)]
enum Column {
    Name,
    Id,
    Released,
    Source,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Item {
    source: SourceKind,
    id: String,
    name: String,
    vendor: String,
    variant: Variant,
    held: Option<String>,
    latest: String,
    released: Option<String>,
}

impl Item {
    fn job(&self) -> String {
        job(self.source, &self.id, &self.variant, &self.latest)
    }

    fn key(&self, by: Column) -> String {
        match by {
            Column::Name => self.name.to_lowercase(),
            Column::Id => self.id.to_lowercase(),
            Column::Released => self.released.clone().unwrap_or_default(),
            Column::Source => self.source.label().to_lowercase(),
        }
    }

    fn matches(&self, text: &str) -> bool {
        [&self.name, &self.vendor, &self.id]
            .iter()
            .any(|s| s.to_lowercase().contains(text))
    }
}

#[component]
pub fn Updates() -> impl IntoView {
    let c = ctx();
    // Everything is ticked until it is unticked.
    let off = RwSignal::new(HashSet::<String>::new());
    let working = c.updating;
    let filter = RwSignal::new(String::new());
    // The column, and whether the last comes first.
    let sort = RwSignal::new((Column::Name, false));
    let all = Memo::new(move |_| -> Vec<Item> {
        c.library()
            .map(|l| l.apps)
            .unwrap_or_default()
            .into_iter()
            .flat_map(|a| {
                let app = a.app;
                a.variants.into_iter().filter_map(move |v| {
                    (v.status == Status::Update).then(|| {
                        Some(Item {
                            source: app.source,
                            id: app.id.clone(),
                            name: app.name.clone(),
                            vendor: app.vendor.clone(),
                            held: v.held.first().map(|h| h.media.version.clone()),
                            latest: v.latest?,
                            released: v.released,
                            variant: v.variant,
                        })
                    })?
                })
            })
            .collect()
    });
    let items = Memo::new(move |_| -> Vec<Item> {
        let text = filter.get().trim().to_lowercase();
        let mut list = all.get();
        list.retain(|i| i.matches(&text));
        let (by, last_first) = sort.get();
        list.sort_by_cached_key(|i| (i.key(by), i.name.to_lowercase()));
        if last_first {
            list.reverse();
        }
        list
    });
    let trouble = move || -> Vec<(App, VariantView)> {
        c.library()
            .map(|l| l.apps)
            .unwrap_or_default()
            .into_iter()
            .flat_map(|a| {
                let app = a.app;
                a.variants
                    .into_iter()
                    .filter(|v| matches!(v.status, Status::Failed | Status::NotFound))
                    .map(move |v| (app.clone(), v))
            })
            .collect()
    };
    // Only what is on screen: a filter never downloads something it hides.
    let chosen = move || -> Vec<Item> {
        off.with(|o| {
            items
                .get()
                .into_iter()
                .filter(|i| !o.contains(&i.job()))
                .collect()
        })
    };
    let get = move |_| {
        let list = chosen();
        working.set(true);
        spawn_local(async move {
            let (mut done, mut failed) = (0, 0);
            for i in list {
                if c.download(i.source, &i.id, &i.variant, &i.latest).await {
                    done += 1;
                } else {
                    failed += 1;
                }
            }
            working.set(false);
            if failed == 0 {
                c.say(format!("Downloaded {done}. They are in the library."));
            } else {
                c.fail(format!(
                    "Downloaded {done}, and {failed} failed. The list says why."
                ));
            }
        });
    };
    let scanned = move || {
        c.library()
            .and_then(|l| Some((l.scanned_at?, l.scanned_by?)))
    };
    view! {
        <section class="page wide">
            <h1>"Updates"</h1>
            <p class="hush">{move || match scanned() {
                Some((at, by)) => format!("Scanned {} by {by}", when(&at)),
                None => "The library has not been scanned yet.".into(),
            }}</p>
            <Show when=move || !all.with(Vec::is_empty) fallback=move || view! {
                <p>{move || if scanned().is_some() { "No newer versions were found." } else { "Scan to see which applications have a newer version." }}</p>
                <div class="actions">
                    <button class="main" disabled=move || c.running(SCAN) on:click=move |_| c.scan()>"Scan now"</button>
                    <button on:click=move |_| c.page.set(Page::Library)>"Go to library"</button>
                </div>
            }>
                <div class="actions">
                    <button class="main" disabled=move || working.get() || chosen().is_empty() on:click=get>
                        {move || if working.get() { "Downloading…".to_string() } else { format!("Download selected ({})", chosen().len()) }}
                    </button>
                    <input type="search" placeholder="Filter by name, vendor or id" aria-label="Filter updates"
                        prop:value=move || filter.get()
                        on:input=move |e| filter.set(event_target_value(&e))/>
                    <span class="hush">{move || {
                        let (shown, total) = (items.with(Vec::len), all.with(Vec::len));
                        let updates = if total == 1 { "update" } else { "updates" };
                        if shown == total { format!("{total} {updates}") } else { format!("{shown} of {total} {updates}") }
                    }}</span>
                </div>
                <div class="table">
                    <table>
                        <thead><tr>
                            <th class="tick"><input type="checkbox" aria-label="Select all"
                                disabled=move || working.get() || items.with(Vec::is_empty)
                                prop:checked=move || !items.with(Vec::is_empty) && chosen().len() == items.with(Vec::len)
                                prop:indeterminate=move || { let n = chosen().len(); n > 0 && n < items.with(Vec::len) }
                                on:change=move |e| {
                                    let on = event_target_checked(&e);
                                    let shown: Vec<_> = items.with_untracked(|l| l.iter().map(Item::job).collect());
                                    off.update(|o| for k in shown {
                                        if on { o.remove(&k); } else { o.insert(k); }
                                    });
                                }/></th>
                            <Heading sort by=Column::Name text="Application"/>
                            <Heading sort by=Column::Id text="Package ID"/>
                            <th>"Installer"</th>
                            <th>"In library"</th>
                            <th>"New version"</th>
                            <Heading sort by=Column::Released text="Released"/>
                            <Heading sort by=Column::Source text="Source"/>
                        </tr></thead>
                        <tbody>
                            <For each=move || items.get() key=Item::clone let:i>
                                <Row i off/>
                            </For>
                            <Show when=move || items.with(Vec::is_empty)>
                                <tr><td></td><td colspan="7">"No update matches the filter."</td></tr>
                            </Show>
                        </tbody>
                    </table>
                </div>
            </Show>
            {move || {
                let t = trouble();
                (!t.is_empty()).then(|| view! {
                    <h2>"Could not be scanned"</h2>
                    <div class="table">
                        <table>
                            <thead><tr>
                                <th>"Application"</th><th>"Package ID"</th><th>"Installer"</th><th>"Source"</th><th>"Why"</th>
                            </tr></thead>
                            <tbody>
                                {t.into_iter().map(|(app, v)| view! {
                                    <tr>
                                        <td><b>{app.name}</b><small class="hush">{app.vendor}</small></td>
                                        <td class="id">{app.id}</td>
                                        <td>{v.variant.label()}</td>
                                        <td>{app.source.label()}</td>
                                        <td class="bad">{v.reason.clone().unwrap_or_else(|| v.status.label().into())}</td>
                                    </tr>
                                }).collect_view()}
                            </tbody>
                        </table>
                    </div>
                })
            }}
        </section>
    }
}

/// A column's name that sorts by it, and the other way round when pressed again.
#[component]
fn Heading(sort: RwSignal<(Column, bool)>, by: Column, text: &'static str) -> impl IntoView {
    let order = move || match sort.get() {
        (c, false) if c == by => "ascending",
        (c, true) if c == by => "descending",
        _ => "none",
    };
    view! {
        <th aria-sort=order>
            <button on:click=move |_| sort.update(|s| {
                // The newest release is what one looks for first.
                *s = if s.0 == by { (by, !s.1) } else { (by, by == Column::Released) };
            })>
                {text}
                <span aria-hidden="true">{move || match order() {
                    "ascending" => "▲",
                    "descending" => "▼",
                    _ => "",
                }}</span>
            </button>
        </th>
    }
}

#[component]
fn Row(i: Item, off: RwSignal<HashSet<String>>) -> impl IntoView {
    let c = ctx();
    let (k1, k2, k3) = (i.job(), i.job(), i.job());
    let label = format!("Download {} {}", i.name, i.latest);
    view! {
        <tr>
            <td class="tick"><input type="checkbox" aria-label=label
                disabled=move || c.updating.get()
                prop:checked=move || off.with(|o| !o.contains(&k1))
                on:change=move |e| off.update(|o| {
                    if event_target_checked(&e) { o.remove(&k2); } else { o.insert(k2.clone()); }
                })/></td>
            <td>
                <b>{i.name.clone()}</b>
                <small class="hush">{i.vendor.clone()}</small>
                {move || {
                    if let Some(t) = c.jobs.with(|j| j.get(&k3).cloned()) {
                        Some(view! { <small class="told">{t}</small> }.into_any())
                    } else {
                        c.failed.with(|f| f.get(&k3).cloned())
                            .map(|t| view! { <small class="bad">{t}</small> }.into_any())
                    }
                }}
            </td>
            <td class="id">{i.id.clone()}</td>
            <td>{i.variant.label()}</td>
            <td class="number">{i.held.clone().unwrap_or_else(|| "none".into())}</td>
            <td><span class="number new">{i.latest.clone()}</span></td>
            <td>{i.released.clone().unwrap_or_else(|| "Not stated".into())}</td>
            <td>{i.source.label()}</td>
        </tr>
    }
}
