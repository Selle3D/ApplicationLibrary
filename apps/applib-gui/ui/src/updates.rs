//! What the last scan found, and downloading what is ticked.

use std::collections::HashSet;

use applib_types::{SourceKind, Status, Variant, VariantView};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::{Page, SCAN, ctx, job, when};

#[derive(Clone)]
struct Item {
    source: SourceKind,
    id: String,
    name: String,
    variant: Variant,
    held: Option<String>,
    latest: String,
}

impl Item {
    fn job(&self) -> String {
        job(self.source, &self.id, &self.variant, &self.latest)
    }
}

#[component]
pub fn Updates() -> impl IntoView {
    let c = ctx();
    // Everything is ticked until it is unticked.
    let off = RwSignal::new(HashSet::<String>::new());
    let working = c.updating;
    let items = move || -> Vec<Item> {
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
                            held: v.held.first().map(|h| h.media.version.clone()),
                            latest: v.latest?,
                            variant: v.variant,
                        })
                    })?
                })
            })
            .collect()
    };
    let trouble = move || -> Vec<(String, VariantView)> {
        c.library()
            .map(|l| l.apps)
            .unwrap_or_default()
            .into_iter()
            .flat_map(|a| {
                let name = a.app.name;
                a.variants
                    .into_iter()
                    .filter(|v| matches!(v.status, Status::Failed | Status::NotFound))
                    .map(move |v| (name.clone(), v))
            })
            .collect()
    };
    let chosen = move || -> Vec<Item> {
        off.with(|o| {
            items()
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
        <section class="page">
            <h1>"Updates"</h1>
            <p class="hush">{move || match scanned() {
                Some((at, by)) => format!("Scanned {} by {by}", when(&at)),
                None => "The library has not been scanned yet.".into(),
            }}</p>
            <Show when=move || !items().is_empty() fallback=move || view! {
                <p>{move || if scanned().is_some() { "No newer versions were found." } else { "Scan to see which applications have a newer version." }}</p>
                <div class="actions">
                    <button class="main" disabled=move || c.running(SCAN) on:click=move |_| c.scan()>"Scan now"</button>
                    <button on:click=move |_| c.page.set(Page::Library)>"Go to library"</button>
                </div>
            }>
                <ul class="updates">
                    <For each=items key=Item::job let:i>
                        {
                            let (k1, k2, k3) = (i.job(), i.job(), i.job());
                            view! {
                                <li>
                                    <label class="check">
                                        <input type="checkbox"
                                            disabled=move || working.get()
                                            prop:checked=move || off.with(|o| !o.contains(&k1))
                                            on:change=move |e| off.update(|o| {
                                                if event_target_checked(&e) { o.remove(&k2); } else { o.insert(k2.clone()); }
                                            })/>
                                        <span><b>{i.name.clone()}</b>
                                            <small class="hush">{format!("{} {}", i.source.label(), i.variant.label())}</small></span>
                                    </label>
                                    <span class="number">{i.held.clone().unwrap_or_else(|| "none".into())}</span>
                                    <span class="hush" aria-label="to">"→"</span>
                                    <span class="number new">{i.latest.clone()}</span>
                                    <span class="told">{move || {
                                        let k = &k3;
                                        if let Some(t) = c.jobs.with(|j| j.get(k).cloned()) {
                                            view! { <span>{t}</span> }.into_any()
                                        } else {
                                            view! { <span class="bad">{c.failed.with(|f| f.get(k).cloned())}</span> }.into_any()
                                        }
                                    }}</span>
                                </li>
                            }
                        }
                    </For>
                </ul>
                <button class="main" disabled=move || working.get() || chosen().is_empty() on:click=get>
                    {move || if working.get() { "Downloading…".to_string() } else { format!("Download selected ({})", chosen().len()) }}
                </button>
            </Show>
            {move || {
                let t = trouble();
                (!t.is_empty()).then(|| view! {
                    <h2>"Could not be scanned"</h2>
                    <ul class="updates">
                        {t.into_iter().map(|(name, v)| view! {
                            <li>
                                <span class="check"><span><b>{name}</b>
                                    <small class="hush">{format!("{} {}", v.variant.source.label(), v.variant.label())}</small></span></span>
                                <span class="told bad">{v.reason.clone().unwrap_or_else(|| v.status.label().into())}</span>
                            </li>
                        }).collect_view()}
                    </ul>
                })
            }}
        </section>
    }
}
