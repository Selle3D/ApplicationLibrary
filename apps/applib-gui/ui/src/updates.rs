//! Every application with the version kept and the newest there is, and downloading what is
//! ticked.

use std::collections::HashSet;

use applib_types::{SourceKind, Status, Variant};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::{Icon, Page, SCAN, ctx, job, when};

/// What the list can be sorted by.
#[derive(Clone, Copy, PartialEq)]
enum Column {
    Name,
    Id,
    Status,
    Released,
    Source,
}

/// Which of the applications are listed.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    All,
    Updates,
    Problems,
}

impl Part {
    fn has(self, i: &Item) -> bool {
        match self {
            Part::All => true,
            Part::Updates => i.is_update(),
            Part::Problems => matches!(i.status, Status::Failed | Status::NotFound),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Item {
    key: String,
    source: SourceKind,
    id: String,
    name: String,
    vendor: String,
    variant: Variant,
    held: Option<String>,
    latest: Option<String>,
    released: Option<String>,
    status: Status,
    reason: Option<String>,
}

impl Item {
    fn is_update(&self) -> bool {
        self.status == Status::Update && self.latest.is_some()
    }

    fn job(&self) -> String {
        let latest = self.latest.as_deref().unwrap_or_default();
        job(self.source, &self.id, &self.variant, latest)
    }

    fn sort_key(&self, by: Column) -> String {
        match by {
            Column::Name => self.name.to_lowercase(),
            Column::Id => self.id.to_lowercase(),
            // What there is something to do about comes first.
            Column::Status => match self.status {
                Status::Update => "0",
                Status::Failed => "1",
                Status::NotFound => "2",
                Status::Unknown => "3",
                Status::UpToDate => "4",
            }
            .into(),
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
    // Every update is ticked until it is unticked.
    let off = RwSignal::new(HashSet::<String>::new());
    let working = c.updating;
    let filter = RwSignal::new(String::new());
    let part = RwSignal::new(Part::All);
    // The column, and whether the last comes first.
    let sort = RwSignal::new((Column::Status, false));
    let all = Memo::new(move |_| -> Vec<Item> {
        c.library()
            .map(|l| l.apps)
            .unwrap_or_default()
            .into_iter()
            .flat_map(|a| {
                let app = a.app;
                a.variants.into_iter().map(move |v| Item {
                    key: app.key(),
                    source: app.source,
                    id: app.id.clone(),
                    name: app.name.clone(),
                    vendor: app.vendor.clone(),
                    held: v.held.first().map(|h| h.media.version.clone()),
                    latest: v.latest,
                    released: v.released,
                    status: v.status,
                    reason: v.reason,
                    variant: v.variant,
                })
            })
            .collect()
    });
    let items = Memo::new(move |_| -> Vec<Item> {
        let text = filter.get().trim().to_lowercase();
        let mut list = all.get();
        list.retain(|i| part.get().has(i) && i.matches(&text));
        let (by, last_first) = sort.get();
        list.sort_by_cached_key(|i| i.name.to_lowercase());
        list.sort_by_cached_key(|i| i.sort_key(by));
        if last_first {
            list.reverse();
        }
        list
    });
    // Only what is on screen: a filter never downloads something it hides.
    let offered = Memo::new(move |_| -> Vec<Item> {
        let mut list = items.get();
        list.retain(Item::is_update);
        list
    });
    let chosen = Memo::new(move |_| -> Vec<Item> {
        let mut list = offered.get();
        off.with(|o| list.retain(|i| !o.contains(&i.job())));
        list
    });
    let get = move |_| {
        let list = chosen.get_untracked();
        working.set(true);
        spawn_local(async move {
            let (mut done, mut failed) = (0, 0);
            for i in list {
                let latest = i.latest.unwrap_or_default();
                if c.download(i.source, &i.id, &i.variant, &latest).await {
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
                None => "Not scanned yet. Scan to see which applications have a newer version.".into(),
            }}</p>
            <Show when=move || !all.with(Vec::is_empty) fallback=move || view! {
                <p>"The library is empty."</p>
                <div class="actions">
                    <button class="main" on:click=move |_| c.page.set(Page::Add)>"Add an application"</button>
                </div>
            }>
                <div class="actions">
                    <button class="main" disabled=move || working.get() || chosen.with(Vec::is_empty) on:click=get>
                        {move || if working.get() { "Downloading…".to_string() } else { format!("Download selected ({})", chosen.with(Vec::len)) }}
                    </button>
                    <div class="seg" role="group" aria-label="Show">
                        {[(Part::All, "All"), (Part::Updates, "Updates"), (Part::Problems, "Problems")].map(|(p, name)| view! {
                            <button aria-pressed=move || (part.get() == p).to_string() on:click=move |_| part.set(p)>
                                {name}
                                <span>{move || all.with(|l| l.iter().filter(|i| p.has(i)).count())}</span>
                            </button>
                        }).collect_view()}
                    </div>
                    <input type="search" placeholder="Filter by name, vendor or id" aria-label="Filter applications"
                        prop:value=move || filter.get()
                        on:input=move |e| filter.set(event_target_value(&e))/>
                </div>
                <div class="table">
                    <table>
                        <thead><tr>
                            <th class="tick"><input type="checkbox" aria-label="Select all updates"
                                disabled=move || working.get() || offered.with(Vec::is_empty)
                                prop:checked=move || !chosen.with(Vec::is_empty) && chosen.with(Vec::len) == offered.with(Vec::len)
                                prop:indeterminate=move || { let n = chosen.with(Vec::len); n > 0 && n < offered.with(Vec::len) }
                                on:change=move |e| {
                                    let on = event_target_checked(&e);
                                    let shown: Vec<_> = offered.with_untracked(|l| l.iter().map(Item::job).collect());
                                    off.update(|o| for k in shown {
                                        if on { o.remove(&k); } else { o.insert(k); }
                                    });
                                }/></th>
                            <Heading sort by=Column::Name text="Application"/>
                            <Heading sort by=Column::Id text="Package ID"/>
                            <th>"Installer"</th>
                            <th>"In library"</th>
                            <th>"Newest"</th>
                            <Heading sort by=Column::Status text="Status"/>
                            <Heading sort by=Column::Released text="Released"/>
                            <Heading sort by=Column::Source text="Source"/>
                        </tr></thead>
                        <tbody>
                            <For each=move || items.get() key=Item::clone let:i>
                                <Row i off/>
                            </For>
                            <Show when=move || items.with(Vec::is_empty)>
                                <tr><td></td><td colspan="8">{move || {
                                    if !filter.with(|f| f.trim().is_empty()) {
                                        "Nothing matches the filter."
                                    } else if part.get() == Part::Problems {
                                        "Every application could be scanned."
                                    } else if scanned().is_some() {
                                        "No newer versions were found."
                                    } else {
                                        "Scan to see which applications have a newer version."
                                    }
                                }}</td></tr>
                            </Show>
                        </tbody>
                    </table>
                </div>
                <Show when=move || scanned().is_none()>
                    <button disabled=move || c.running(SCAN) on:click=move |_| c.scan()>"Scan now"</button>
                </Show>
            </Show>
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
    let update = i.is_update();
    let latest = i.latest.clone().unwrap_or_else(|| "–".into());
    let tick = update.then(|| {
        let (k1, k2) = (i.job(), i.job());
        view! {
            <input type="checkbox" aria-label=format!("Download {} {latest}", i.name)
                disabled=move || c.updating.get()
                prop:checked=move || off.with(|o| !o.contains(&k1))
                on:change=move |e| off.update(|o| {
                    if event_target_checked(&e) { o.remove(&k2); } else { o.insert(k2.clone()); }
                })/>
        }
    });
    let bad = matches!(i.status, Status::Failed | Status::NotFound);
    let status = i.reason.clone().unwrap_or_else(|| i.status.label().into());
    let k = i.job();
    view! {
        <tr>
            <td class="tick">{tick}</td>
            <td class="name">
                <div>
                    <Icon key=i.key.clone() name=i.name.clone()/>
                    <span><b>{i.name.clone()}</b><small class="hush">{i.vendor.clone()}</small></span>
                </div>
            </td>
            <td class="id">{i.id.clone()}</td>
            <td>{i.variant.label()}</td>
            <td class="number">{i.held.clone().unwrap_or_else(|| "none".into())}</td>
            <td><span class="number" class:new=update>{latest}</span></td>
            <td class="status">{move || {
                if let Some(t) = c.jobs.with(|j| j.get(&k).cloned()) {
                    view! { <span class="told">{t}</span> }.into_any()
                } else if let Some(t) = c.failed.with(|f| f.get(&k).cloned()) {
                    view! { <span class="bad">{t}</span> }.into_any()
                } else {
                    view! { <span class:bad=bad class:hush=!bad && !update>{status.clone()}</span> }.into_any()
                }
            }}</td>
            <td>{i.released.clone().unwrap_or_else(|| "–".into())}</td>
            <td>{i.source.label()}</td>
        </tr>
    }
}
