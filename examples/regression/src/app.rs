use crate::issue_3035::Routes3035;
use crate::issue_4005::Routes4005;
use crate::issue_4088::Routes4088;
use crate::issue_4217::Routes4217;
use crate::issue_4268::Routes4268;
use crate::issue_4285::Routes4285;
use crate::issue_4296::Routes4296;
use crate::issue_4324::Routes4324;
use crate::issue_4412::Routes4412;
use crate::issue_4492::Routes4492;
use crate::issue_4512::Routes4512;
use crate::issue_4881::Routes4881;
use crate::issue_4897::Routes4897;
use crate::issue_4908::Routes4908;
use crate::issue_4968::Routes4968;
use crate::issue_4971::Routes4971;
use crate::issue_4980::Routes4980;
use crate::issue_4985::Routes4985;
use crate::issue_4991::Routes4991;
use crate::issue_4992::Routes4992;
use crate::issue_5000::Routes5000;
use crate::issue_5052::Routes5052;
use crate::issue_5054::Routes5054;
use crate::issue_5081::Routes5081;
use crate::keyed_lists::RoutesKeyedLists;
use crate::pr_4015::Routes4015;
use crate::pr_4091::Routes4091;
use crate::pr_4861::Routes4861;
use crate::pr_5016::Routes5016;
use crate::pr_5030::Routes5030;
use crate::pr_5031::Routes5031;
use crate::pr_5036::Routes5036;
use crate::pr_5042::Routes5042;
use crate::pr_5060::Routes5060;
use crate::pr_5072::Routes5072;
use leptos::prelude::*;
use leptos_meta::MetaTags;
use leptos_meta::*;
use leptos_router::components::Route;
use leptos_router::components::Router;
use leptos_router::components::Routes;
use leptos_router::path;

pub fn shell(options: LeptosOptions) -> impl IntoView {
    view! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
                <meta charset="utf-8"/>
                <meta name="viewport" content="width=device-width, initial-scale=1"/>
                <AutoReload options=options.clone()/>
                <HydrationScripts options/>
                <MetaTags/>
            </head>
            <body>
                <App/>
            </body>
        </html>
    }
}

#[component]
pub fn App() -> impl IntoView {
    provide_meta_context();
    let fallback = || view! { "Page not found." }.into_view();
    let (is_routing, set_is_routing) = signal(false);
    provide_context(is_routing);

    view! {
        <Stylesheet id="leptos" href="/pkg/regression.css"/>
        <Router set_is_routing>
            <main>
                <Routes fallback>
                    <Route path=path!("") view=HomePage/>
                    <Routes4091/>
                    <Routes4861/>
                    <Routes4015/>
                    <Routes4088/>
                    <Routes4217/>
                    <Routes3035/>
                    <Routes4005/>
                    <Routes4285/>
                    <Routes4296/>
                    <Routes4324/>
                    <Routes4492/>
                    <Routes4881/>
                    <Routes4897/>
                    <Routes4908/>
                    <Routes4968/>
                    <Routes4971/>
                    <Routes4980/>
                    <Routes4985/>
                    <Routes4991/>
                    <Routes4992/>
                    <Routes5000/>
                    <Routes5016/>
                    <Routes5030/>
                    <Routes5031/>
                    <Routes5036/>
                    <Routes5042/>
                    <Routes5052/>
                    <Routes5054/>
                    <Routes5060/>
                    <Routes5072/>
                    <Routes5081/>
                    <Routes4268/>
                    <Routes4512/>
                    <Routes4412/>
                    <RoutesKeyedLists/>
                </Routes>
            </main>
        </Router>
    }
}

#[server]
async fn server_call() -> Result<(), ServerFnError> {
    tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    Ok(())
}

#[component]
fn HomePage() -> impl IntoView {
    view! {
        <Title text="Regression Tests"/>
        <h1>"Listing of regression tests"</h1>
        <nav>
            <ul>
                <li><a href="/4091/">"4091"</a></li>
                <li><a href="/4015/">"4015"</a></li>
                <li><a href="/4088/">"4088"</a></li>
                <li><a href="/4217/">"4217"</a></li>
                <li><a href="/3035">"3035"</a></li>
                <li><a href="/4005/">"4005"</a></li>
                <li><a href="/4285/">"4285"</a></li>
                <li><a href="/4296/">"4296"</a></li>
                <li><a href="/4324/">"4324"</a></li>
                <li><a href="/4492/">"4492"</a></li>
                <li><a href="/4881">"4881"</a></li>
                <li><a href="/4897">"4897"</a></li>
                <li><a href="/4908">"4908"</a></li>
                <li><a href="/4908/in-order">"4908-in-order"</a></li>
                <li><a href="/4968">"4968"</a></li>
                <li><a href="/4971">"4971"</a></li>
                <li><a href="/4980">"4980"</a></li>
                <li><a href="/4985/suspense">"4985"</a></li>
                <li><a href="/4991/x%2541/tags/a%252Bb">"4991"</a></li>
                <li><a href="/4992">"4992"</a></li>
                <li><a href="/5000">"5000"</a></li>
                <li><a href="/5016">"5016"</a></li>
                <li><a href="/5030/fallback">"5030"</a></li>
                <li><a href="/5031">"5031"</a></li>
                <li><a href="/5036">"5036"</a></li>
                <li><a href="/5042">"5042"</a></li>
                <li><a href="/4861/flat/c">"4861-flat"</a></li>
                <li><a href="/4861/nested/c">"4861-nested"</a></li>
                <li><a href="/5052">"5052"</a></li>
                <li><a href="/5054/missing?q=1">"5054"</a></li>
                <li><a href="/5060/nested">"5060-nested"</a></li>
                <li><a href="/5060/flat">"5060-flat"</a></li>
                <li><a href="/5060/recreated/1/posts">"5060-recreated"</a></li>
                <li><a href="/5072/1/posts">"5072"</a></li>
                <li><a href="/5081">"5081"</a></li>
                <li><a href="/4268/views">"4268-views"</a></li>
                <li><a href="/4268/either">"4268-either"</a></li>
                <li><a href="/4268/custom">"4268-custom"</a></li>
                <li><a href="/4512">"4512"</a></li>
                <li><a href="/4412">"4412"</a></li>
                <li><a href="/keyed-lists">"keyed-lists"</a></li>
            </ul>
        </nav>
    }
}
