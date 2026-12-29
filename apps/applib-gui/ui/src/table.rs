//! What the tables on the pages share.

use leptos::prelude::*;

/// A column's name that sorts by it, and the other way round when pressed again. `sort` is
/// the column, and whether the last comes first.
#[component]
pub fn Heading<C: Copy + PartialEq + Send + Sync + 'static>(
    sort: RwSignal<(C, bool)>,
    by: C,
    text: &'static str,
    /// Starts from the last: the newest or the largest is what one looks for.
    #[prop(optional)]
    last: bool,
) -> impl IntoView {
    let order = move || match sort.get() {
        (c, false) if c == by => "ascending",
        (c, true) if c == by => "descending",
        _ => "none",
    };
    view! {
        <th aria-sort=order>
            <button on:click=move |_| sort.update(|s| {
                *s = if s.0 == by { (by, !s.1) } else { (by, last) };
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
