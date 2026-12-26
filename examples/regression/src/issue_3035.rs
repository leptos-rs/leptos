use leptos::prelude::*;
use leptos_router::components::Route;
use leptos_router::path;
use leptos_router::MatchNestedRoutes;
use reactive_stores::Store;

#[component]
pub fn Routes3035() -> impl MatchNestedRoutes + Clone {
    view! { <Route path=path!("3035") view=Notes/> }.into_inner()
}

#[derive(Clone, Store)]
struct Notebook {
    #[store(key: u32 = |id| *id)]
    notes: Vec<u32>,
}

#[component]
fn Notes() -> impl IntoView {
    let book = Store::new(Notebook { notes: vec![1, 2] });
    let selected = Store::new(1u32);
    let stale = RwSignal::new(false);
    view! {
        <button id="delete" on:click=move |_| {
            selected.set(2);
            book.notes().update(|notes| notes.retain(|id| *id != 1));
        }>"Delete"</button>
        <div id="notes">
            <For each=move || book.notes() key=|note| note.key() let:note>
                <span>
                    {
                        let id = note.key();
                        move || {
                            let active = selected.get() == id;
                            // The final DOM can look correct even if a removed row ran.
                            if !book.notes().with_untracked(|notes| notes.contains(&id)) {
                                stale.set(true);
                            }
                            format!("{id}{}", if active { "*" } else { "" })
                        }
                    }
                </span>
            </For>
        </div>
        <p id="stale">{move || stale.get().to_string()}</p>
    }
}
