pub mod app;
mod issue_3035;
mod issue_4005;
mod issue_4088;
mod issue_4217;
mod issue_4268;
mod issue_4285;
mod issue_4296;
mod issue_4324;
mod issue_4412;
mod issue_4492;
mod issue_4512;
mod issue_4881;
mod issue_4897;
mod issue_4908;
mod issue_4968;
mod issue_4971;
mod issue_4980;
mod issue_4985;
mod issue_4991;
mod issue_4992;
mod issue_5000;
mod issue_5052;
mod issue_5054;
mod issue_5081;
mod keyed_lists;
mod pr_4015;
mod pr_4091;
mod pr_4861;
mod pr_5016;
mod pr_5030;
mod pr_5031;
mod pr_5036;
mod pr_5042;
mod pr_5060;
mod pr_5072;

#[cfg(feature = "hydrate")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
    use app::*;
    console_error_panic_hook::set_once();
    leptos::mount::hydrate_body(App);
}
