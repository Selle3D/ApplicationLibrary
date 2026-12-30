//! Reported security flaws: what was found for a version, and which product in NVD an
//! application is.

use applib_types::flaws::{AppFlaws, Flaw, Reporter, Verdict};
use applib_types::{AppView, SourceKind};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use crate::library::Link;
use crate::{CHECK, Ctx, api, ctx, when};

/// The user has turned it on.
pub fn on(c: Ctx) -> bool {
    c.state
        .with(|s| s.as_ref().is_some_and(|s| s.settings.vulnerabilities))
}

/// What is known of the newest version of each variant kept, the worst of them.
pub fn newest(a: &AppView) -> Verdict {
    let of = |v: &str| {
        a.flaws
            .as_ref()
            .map_or(Verdict::NotChecked, |f| f.verdict(v))
    };
    a.variants
        .iter()
        .filter_map(|v| v.held.first())
        .map(|h| of(&h.media.version))
        .min_by_key(Verdict::rank)
        .unwrap_or(Verdict::NotChecked)
}

/// How many of the other versions kept have known flaws, and whether any is used in attacks.
pub fn older(a: &AppView) -> (usize, bool) {
    let mut seen: Vec<&str> = Vec::new();
    let mut attacked = false;
    for h in a.variants.iter().flat_map(|v| v.held.iter().skip(1)) {
        let version = h.media.version.as_str();
        if let Some(Verdict::Flawed {
            sure: 1..,
            exploited,
            ..
        }) = a.flaws.as_ref().map(|f| f.verdict(version))
            && !seen.contains(&version)
        {
            seen.push(version);
            attacked |= exploited;
        }
    }
    (seen.len(), attacked)
}

/// A verdict in a table.
#[component]
pub fn Mark(verdict: Verdict) -> impl IntoView {
    let known = matches!(verdict, Verdict::Flawed { sure: 1.., .. });
    let attacked = matches!(
        verdict,
        Verdict::Flawed {
            exploited: true,
            ..
        }
    );
    let quiet = !matches!(verdict, Verdict::Flawed { .. });
    view! {
        <span class:bad=known class:hush=quiet>{verdict.label()}</span>
        {attacked.then(|| view! { <small class="bad"><b>"Used in attacks"</b></small> })}
    }
}

/// Looks for flaws in everything kept, or in one application.
pub fn check(c: Ctx, only: Option<(SourceKind, String)>) {
    if c.running(CHECK) {
        return;
    }
    c.start(CHECK, "Checking");
    spawn_local(async move {
        let (source, id) = only.unzip();
        let one = id.is_some();
        let r: Result<(), String> =
            api::call("check", json!({ "job": CHECK, "source": source, "id": id })).await;
        c.end(CHECK);
        match r {
            Ok(()) => {
                c.reload().await;
                if one {
                    return;
                }
                let apps = c.library().map(|l| l.apps).unwrap_or_default();
                let all: Vec<_> = apps.iter().map(newest).collect();
                let flawed = all
                    .iter()
                    .filter(|v| matches!(v, Verdict::Flawed { sure: 1.., .. }))
                    .count();
                let behind = apps.iter().filter(|a| older(a).0 > 0).count();
                let open = all
                    .iter()
                    .filter(|v| {
                        !matches!(v, Verdict::NoneKnown | Verdict::Flawed { sure: 1.., .. })
                    })
                    .count();
                c.say(format!(
                    "Security check finished. Applications with known flaws in the newest version here: {flawed}, in an older one: {behind}. Without a clear answer: {open}."
                ));
            }
            Err(e) => c.fail(e),
        }
    });
}

/// The button that checks everything, and when that was last done.
#[component]
pub fn CheckAll() -> impl IntoView {
    let c = ctx();
    let text = move || match c.jobs.with(|j| j.get(CHECK).cloned()) {
        Some(s) => s.text,
        None => match c.library().and_then(|l| l.checked_at) {
            Some(at) => format!("Last security check {}", when(&at)),
            None => "Not checked for security flaws yet".into(),
        },
    };
    view! {
        <Show when=move || on(c)>
            <button disabled=move || c.running(CHECK) on:click=move |_| check(c, None)>
                {move || if c.running(CHECK) { "Checking…" } else { "Check security" }}
            </button>
            <span class="hush" role="status">{text}</span>
        </Show>
    }
}

/// The flaws of one version.
#[component]
pub fn Flaws(
    source: SourceKind,
    id: String,
    version: String,
    known: Option<AppFlaws>,
) -> impl IntoView {
    let c = ctx();
    let verdict = known
        .as_ref()
        .map_or(Verdict::NotChecked, |k| k.verdict(&version));
    let better = known
        .as_ref()
        .filter(|_| matches!(verdict, Verdict::Flawed { .. }))
        .and_then(|k| k.better(&version).map(String::from));
    let flaws: Vec<Flaw> = known
        .as_ref()
        .map(|k| k.of(&version).to_vec())
        .unwrap_or_default();
    let problems = known
        .as_ref()
        .map(|k| k.problems.clone())
        .unwrap_or_default();
    let at = known
        .as_ref()
        .map(|k| k.at.clone())
        .filter(|a| !a.is_empty());
    let again = {
        let id = id.clone();
        move |_| check(c, Some((source, id.clone())))
    };
    let rows = flaws.into_iter().map(|f| {
        let grave = f.sure && f.score >= Some(70);
        let from: Vec<_> = f.from.iter().map(|r: &Reporter| r.as_str()).collect();
        view! {
            <tr>
                <td><Link url=f.url() text=f.id.clone()/>
                    {(f.exploited).then(|| view! { <small class="bad"><b>"Used in attacks"</b></small> })}</td>
                <td class:bad=grave>{f.rating()}</td>
                <td>{if f.sure { "Yes" } else { "Maybe, see for yourself" }}</td>
                <td class="wrap">{f.summary.clone()}</td>
                <td class="number">{f.published.clone().unwrap_or_default()}</td>
                <td>{from.join(", ")}</td>
            </tr>
        }
    }).collect_view();
    let any = matches!(verdict, Verdict::Flawed { .. });
    view! {
        <h2>{format!("Security of version {version}")}</h2>
        <div class="verdict"><Mark verdict/></div>
        {better.map(|b| view! { <p>{format!("None are known in {b}.")}</p> })}
        {problems.into_iter().map(|p| view! { <p class="hush">{p}</p> }).collect_view()}
        <div class="actions">
            <button disabled=move || c.running(CHECK) on:click=again>"Check this application"</button>
            <span class="hush" role="status">{move || c.jobs.with(|j| j.get(CHECK).map(|s| s.text.clone()))
                .or_else(|| at.as_ref().map(|a| format!("Checked {}", when(a))))}</span>
        </div>
        {any.then(|| view! {
            <div class="table">
                <table>
                    <thead><tr><th>"Flaw"</th><th>"Score"</th><th>"In this version"</th><th>"What"</th><th>"Published"</th><th>"From"</th></tr></thead>
                    <tbody>{rows}</tbody>
                </table>
            </div>
        })}
        <Product source id known/>
    }
}

/// What NVD calls the application: shown, and chosen when the guess is wrong or missing.
#[component]
fn Product(source: SourceKind, id: String, known: Option<AppFlaws>) -> impl IntoView {
    let c = ctx();
    let (products, by_hand, mut offered) = known
        .map(|k| (k.products, k.by_hand, k.candidates))
        .unwrap_or_default();
    for p in &products {
        if !offered.contains(p) {
            offered.push(p.clone());
        }
    }
    let now = match (products.is_empty(), by_hand) {
        (false, false) => format!("Matched to {} in NVD", products.join(", ")),
        (false, true) => format!("Set to {} in NVD", products.join(", ")),
        (true, true) => "Set as not being in NVD".into(),
        (true, false) => "Not matched to a product in NVD".into(),
    };
    let open = RwSignal::new(false);
    let ticked = RwSignal::new(products);
    let other = RwSignal::new(String::new());
    let save = StoredValue::new(move |products: Option<Vec<String>>| {
        let id = id.clone();
        spawn_local(async move {
            let r: Result<(), String> = api::call(
                "name_products",
                json!({ "source": source, "id": id, "products": products }),
            )
            .await;
            match r {
                Ok(()) => check(c, Some((source, id))),
                Err(e) => c.fail(e),
            }
        });
    });
    let chosen = move || {
        let mut all = ticked.get();
        let typed = other.get().trim().to_string();
        if !typed.is_empty() {
            all.push(typed);
        }
        all
    };
    view! {
        <p class="hush">{now}". "
            <button class="plain" aria-expanded=move || open.get().to_string()
                on:click=move |_| open.update(|o| *o = !*o)>"Change"</button></p>
        <Show when=move || open.get()>
            <div class="card">
                <p class="hush">"Tick every product that is this application. The choice applies to everyone who uses the library."</p>
                {offered.iter().cloned().map(|p| {
                    let (p1, p2) = (p.clone(), p.clone());
                    view! {
                        <label class="pickone">
                            <input type="checkbox" prop:checked=move || ticked.with(|t| t.contains(&p1))
                                on:change=move |e| ticked.update(|t| {
                                    t.retain(|x| *x != p2);
                                    if event_target_checked(&e) { t.push(p2.clone()); }
                                })/>
                            <span class="path">{p}</span>
                        </label>
                    }
                }).collect_view()}
                <label class="field">
                    <span class="hush">"Another, as vendor:product"</span>
                    <input type="search" prop:value=move || other.get()
                        on:input=move |e| other.set(event_target_value(&e))/>
                </label>
                <div class="actions">
                    <button class="main" disabled=move || c.running(CHECK) || chosen().is_empty()
                        on:click=move |_| save.with_value(|s| s(Some(chosen())))>"Save and check"</button>
                    <button disabled=move || c.running(CHECK)
                        on:click=move |_| save.with_value(|s| s(Some(Vec::new())))>"Not in NVD"</button>
                    {by_hand.then(|| view! {
                        <button disabled=move || c.running(CHECK)
                            on:click=move |_| save.with_value(|s| s(None))>"Match automatically"</button>
                    })}
                </div>
            </div>
        </Show>
    }
}
