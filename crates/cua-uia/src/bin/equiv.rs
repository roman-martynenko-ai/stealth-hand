//! Equivalence gate (M2 harness): randomised resolves on a live fixture, fast path vs slow full walk.
//! Usage: cua-uia-equiv <hwnd> <iters> <seed> <out.jsonl>
use cua_protocol::*;
use cua_uia::uia::init_mta;
use cua_uia::Engine;
use std::io::Write;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let hwnd: u64 = a[1].parse().unwrap();
    // same hold the daemon keeps for a whole background step (no-activate style for the run): the equivalence
    // harness must not take the user's foreground either
    let _hold = cua_uia::bgmsg::NoActivateGuard::new(cua_uia::winutil::hwnd_of(hwnd));
    let iters: usize = a[2].parse().unwrap();
    let mut rng = Rng(a[3].parse::<u64>().unwrap() * 2654435761 + 88172645463325252);
    let mut out = std::fs::File::create(&a[4]).unwrap();
    init_mta().unwrap();
    let mut eng = Engine::new().unwrap();
    let (mut pool, _, _, _) = eng.observe(hwnd, 5000).unwrap();
    let pid = pool.first().map(|n| n.pid).unwrap_or(0);
    let mut seen_names: Vec<String> = pool.iter().map(|n| n.name.clone()).collect();
    let (mut n_mut, mut n_mis) = (0u32, 0u32);
    let mut fast_us: std::collections::BTreeMap<String, Vec<u64>> = Default::default();
    let mut last_mut = String::new();
    let mut last_mut_i: i64 = -1;
    for i in 0..iters {
        if i % 8 == 0 {
            if let Ok((p, _, _, _)) = eng.observe(hwnd, 5000) {
                for n in &p {
                    if !seen_names.contains(&n.name) && seen_names.len() < 400 {
                        seen_names.push(n.name.clone());
                    }
                }
                pool = p;
            }
        }
        // randomly mutate application state through the runtime's own actions
        if rng.below(100) < 45 {
            let cands: Vec<&NodeInfo> = pool
                .iter()
                .filter(|n| {
                    n.enabled
                        && !n.automation_id.is_empty()
                        && !matches!(
                            n.automation_id.as_str(),
                            "modal_btn" | "kill_btn" | "victim_btn"
                        )
                        && matches!(n.role.as_str(), "Button" | "CheckBox" | "Edit")
                })
                .collect();
            if !cands.is_empty() {
                let t = cands[rng.below(cands.len())];
                let (op, value, state) = match t.role.as_str() {
                    "Button" => (Op::Invoke, None, None),
                    "CheckBox" => (Op::EnsureToggle, None, Some(rng.below(2) == 1)),
                    _ => (Op::SetValue, Some(format!("v{}", rng.below(1000))), None),
                };
                let r = eng.act(&WorkerRequest::Act {
                    hwnd,
                    op,
                    selector: Selector {
                        automation_id: Some(t.automation_id.clone()),
                        role: Some(t.role.clone()),
                        ..Default::default()
                    },
                    value,
                    nth: None,
                    format: None,
                    item: None,
                    state,
                    keys: None,
                    to: None,
                    require_unique: false,
                    require_enabled: false,
                    allow_physical: false,
                    allowed_pid: pid,
                    background: true,
                });
                if r.executed {
                    n_mut += 1;
                }
                last_mut = format!(
                    "{:?} id={} role={} executed={}",
                    op, t.automation_id, t.role, r.executed
                );
                last_mut_i = i as i64;
            }
        }
        if std::env::var_os("CUA_EQ_STRICT").is_some() {
            // stable-state mode: let every app timer / async handler finish before comparing
            std::thread::sleep(std::time::Duration::from_millis(900));
        }
        if rng.below(3) == 0 {
            std::thread::sleep(std::time::Duration::from_millis(rng.below(60) as u64));
        }
        for _ in 0..4 {
            let strict = rng.below(2) == 0;
            let base = if pool.is_empty() || rng.below(10) == 0 {
                None
            } else {
                Some(&pool[rng.below(pool.len())])
            };
            let (kind, sel) = match (rng.below(8), base) {
                (0, Some(n)) => (
                    "name",
                    Selector {
                        name: Some(n.name.clone()),
                        ..Default::default()
                    },
                ),
                (1, Some(n)) => (
                    "role_name",
                    Selector {
                        name: Some(n.name.clone()),
                        role: Some(n.role.clone()),
                        ..Default::default()
                    },
                ),
                (2, Some(n)) => (
                    "id",
                    Selector {
                        automation_id: Some(n.automation_id.clone()),
                        ..Default::default()
                    },
                ),
                (3, Some(n)) => (
                    "id_name",
                    Selector {
                        automation_id: Some(n.automation_id.clone()),
                        name: Some(n.name.clone()),
                        ..Default::default()
                    },
                ),
                (4, Some(n)) => (
                    "name_upper_ws",
                    Selector {
                        name: Some(format!("  {}  ", n.name.to_uppercase())),
                        role: Some(n.role.clone()),
                        ..Default::default()
                    },
                ),
                (5, _) => {
                    let nm = seen_names[rng.below(seen_names.len().max(1))].clone();
                    (
                        "stale_name",
                        Selector {
                            name: Some(nm),
                            ..Default::default()
                        },
                    )
                }
                (6, _) => (
                    "nonexistent",
                    Selector {
                        name: Some(format!("zz-none-{}", rng.below(1000))),
                        ..Default::default()
                    },
                ),
                (_, Some(n)) => (
                    "ancestor_name",
                    Selector {
                        name: Some(n.name.clone()),
                        ancestor: Some(Box::new(Selector {
                            role: Some("Window".into()),
                            ..Default::default()
                        })),
                        ..Default::default()
                    },
                ),
                _ => (
                    "nonexistent",
                    Selector {
                        name: Some("zz".into()),
                        ..Default::default()
                    },
                ),
            };
            eng.retry_log.borrow_mut().clear();
            match eng.equiv(hwnd, &sel, strict) {
                Ok((f, s)) => {
                    fast_us
                        .entry(kind.to_string())
                        .or_default()
                        .push(eng.last_fast_us.get());
                    let same = f == s;
                    let mut recheck = String::new();
                    if !same {
                        n_mis += 1;
                        recheck = match eng.equiv(hwnd, &sel, strict) {
                            Ok((f2, s2)) => format!("recheck same={}", f2 == s2),
                            Err(e2) => format!("recheck_err {e2}"),
                        };
                    }
                    let _ = writeln!(
                        out,
                        "{}",
                        serde_json::json!({"i":i,"kind":kind,"strict":strict,"same":same,"n_fast":f.len(),"n_slow":s.len(),"sel":sel,"fast":if same {serde_json::Value::Null} else {serde_json::json!(f)},"slow":if same {serde_json::Value::Null} else {serde_json::json!(s)},"recheck":recheck})
                    );
                }
                Err(e) => {
                    // diagnosis: immediate retry of the same selector (transient vs persistent), last mutation
                    let flog = format!("{:?}", eng.retry_log.borrow());
                    eng.retry_log.borrow_mut().clear();
                    let t0 = std::time::Instant::now();
                    let mut tries = 0u32;
                    let retry = loop {
                        tries += 1;
                        match eng.equiv(hwnd, &sel, strict) {
                            Ok((f, s)) => {
                                break format!(
                                    "retry_ok same={} tries={} after_ms={}",
                                    f == s,
                                    tries,
                                    t0.elapsed().as_millis()
                                )
                            }
                            Err(e2) if tries >= 100 => break format!("retry_err {e2}"),
                            Err(_) => std::thread::sleep(std::time::Duration::from_millis(5)),
                        }
                    };
                    let _ = writeln!(
                        out,
                        "{}",
                        serde_json::json!({"i":i,"kind":kind,"error":e,"retry":retry,"last_mutation":last_mut,"last_mutation_i":last_mut_i,"sel":sel,"attempts_ms_code":flog})
                    );
                }
            }
        }
    }
    let lat: serde_json::Map<String, serde_json::Value> = fast_us
        .into_iter()
        .map(|(k, mut v)| {
            v.sort_unstable();
            let q = |p: usize| v[(v.len() * p / 100).min(v.len() - 1)];
            (
                k,
                serde_json::json!({"n":v.len(),"p50_us":q(50),"p95_us":q(95)}),
            )
        })
        .collect();
    println!(
        "{{\"mutations\":{n_mut},\"mismatches\":{n_mis},\"hits\":{},\"misses\":{},\"transient_retries\":{},\"fast_latency\":{}}}",
        eng.hits.get(),
        eng.misses.get(),
        eng.transient_retries.get(),
        serde_json::Value::Object(lat)
    );
}
