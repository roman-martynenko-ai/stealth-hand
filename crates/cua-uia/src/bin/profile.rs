//! Hot-path micro profile (M2 harness tool). Usage: cua-uia-profile <hwnd> <automation_id> [iters]
use cua_uia::uia::init_mta;
use cua_uia::Engine;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let hwnd: u64 = a.get(1).and_then(|s| s.parse().ok()).expect("hwnd");
    if a.get(2).map(|s| s.as_str()) == Some("--uia-only-select") {
        init_mta().expect("com");
        let eng = Engine::new().expect("uia");
        let name = a.get(3).cloned().expect("item name");
        match eng.uia_only_select(hwnd, &name) {
            Ok(sel) => println!("{{\"found\":true,\"uia_is_selected\":{sel}}}"),
            Err(e) => println!("{{\"found\":false,\"error\":{:?}}}", e),
        }
        return;
    }
    let aid = a.get(2).cloned().expect("automation id");
    let iters: usize = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(30);
    init_mta().expect("com");
    let eng = Engine::new().expect("uia");
    for (n, med, p95) in eng.profile(hwnd, &aid, iters) {
        println!("{{\"op\":\"{n}\",\"median_us\":{med},\"p95_us\":{p95},\"n\":{iters}}}");
    }
}
