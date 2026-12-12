//! cua-learn: the learning loop. Reads the daemon audit log (`--audit` JSONL, events `program` with a privacy-scrubbed
//! `shape`), groups repeated VERIFIED programs by (window class, step shape), proposes parameterised recipes to
//! skills/candidates/learned_<class>.json, optionally replays each recipe on a running fixture window (`--replay`) and marks it
//! `promotable` only when every replay is verified_success with 0 foreground steps (100 %).
//!
//! usage: cua-learn --audit FILE [--out skills/candidates] [--min-runs 2] [--replay [--pipe P] [--scratch build/learn] [--replays 2]]
use cua_skills::{safe_name, AppSkill, Client};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

fn norm_sig(v: &Value) -> Value {
    match v {
        Value::Object(o) => {
            let mut m = Map::new();
            for (k, x) in o {
                match k.as_str() {
                    "id" => {}
                    "item" | "state" | "keys" | "nth" => {
                        m.insert(k.clone(), json!("~"));
                    }
                    "predicate" | "expect" => {
                        m.insert(k.clone(), json!("P"));
                    }
                    "value" if x.get("class").is_some() => {
                        m.insert(k.clone(), json!({"class": x["class"]}));
                    }
                    _ => {
                        m.insert(k.clone(), norm_sig(x));
                    }
                }
            }
            Value::Object(m)
        }
        Value::Array(a) => Value::Array(a.iter().map(norm_sig).collect()),
        _ => v.clone(),
    }
}

struct Ctx {
    nruns: usize,
    params: BTreeMap<String, Value>,
    /// value param -> per-run hash of its value (to link predicates)
    hashes: BTreeMap<String, Vec<String>>,
    dropped: Vec<String>,
    n: usize,
}

impl Ctx {
    fn new_param(&mut self, base: &str, spec: Value) -> String {
        self.n += 1;
        let name = format!("{base}{}", self.n);
        self.params.insert(name.clone(), spec);
        name
    }
}

/// All-or-nothing: every `h:<hash>` leaf must map to the same value param in every run, other leaves must be equal.
fn link_pred(runs: &[&Value], cx: &Ctx) -> Option<Value> {
    match runs[0] {
        Value::String(s0) if s0.starts_with("h:") => {
            for (pn, hs) in &cx.hashes {
                let ok = hs.len() == runs.len()
                    && runs.iter().enumerate().all(|(i, r)| {
                        r.as_str().and_then(|s| s.strip_prefix("h:")) == Some(hs[i].as_str())
                    });
                if ok {
                    return Some(json!(format!("{{{{{pn}}}}}")));
                }
            }
            None
        }
        Value::Object(o) => {
            let mut m = Map::new();
            for k in o.keys() {
                let sub: Vec<&Value> = runs.iter().filter_map(|r| r.get(k)).collect();
                if sub.len() != runs.len() {
                    return None;
                }
                m.insert(k.clone(), link_pred(&sub, cx)?);
            }
            Some(Value::Object(m))
        }
        Value::Array(a) => {
            let mut out = vec![];
            for i in 0..a.len() {
                let sub: Vec<&Value> = runs.iter().filter_map(|r| r.get(i)).collect();
                if sub.len() != runs.len() {
                    return None;
                }
                out.push(link_pred(&sub, cx)?);
            }
            Some(Value::Array(out))
        }
        other => runs.iter().all(|r| *r == other).then(|| other.clone()),
    }
}

/// First pass (DFS): register one param `v<k>` per free-text value, remember its per-run hashes.
fn collect_values(runs: &[&Value], cx: &mut Ctx, vcount: &mut usize) {
    match runs[0] {
        Value::Object(o) => {
            for k in o.keys() {
                let sub: Vec<&Value> = runs.iter().filter_map(|r| r.get(k)).collect();
                if sub.len() != runs.len() {
                    continue;
                }
                if k == "value" && sub[0].get("class").is_some() {
                    *vcount += 1;
                    let name = format!("v{}", *vcount);
                    let class = sub[0]["class"].as_str().unwrap_or("text");
                    let ty = if class == "path" { "path" } else { "string" };
                    let maxlen = sub
                        .iter()
                        .filter_map(|x| x["len"].as_u64())
                        .max()
                        .unwrap_or(100)
                        .max(16)
                        * 2;
                    cx.params.insert(
                        name.clone(),
                        json!({"type": ty, "required": true, "max_len": maxlen,
                               "sample": match class { "digits" => "4711", "alpha" => "alpha", "alnum" => "a1b2", "path" => "C:/tmp/x.txt", _ => "sample" },
                               "description": format!("learned value, class {class}")}),
                    );
                    cx.hashes.insert(
                        name,
                        sub.iter()
                            .map(|x| x["h"].as_str().unwrap_or("").to_string())
                            .collect(),
                    );
                } else if !matches!(
                    k.as_str(),
                    "item" | "keys" | "state" | "nth" | "predicate" | "expect"
                ) {
                    collect_values(&sub, cx, vcount);
                }
            }
        }
        Value::Array(a) => {
            for i in 0..a.len() {
                let sub: Vec<&Value> = runs.iter().filter_map(|r| r.get(i)).collect();
                if sub.len() == runs.len() {
                    collect_values(&sub, cx, vcount);
                }
            }
        }
        _ => {}
    }
}

fn build(runs: &[&Value], cx: &mut Ctx, vi: &mut usize) -> Value {
    match runs[0] {
        Value::Object(o) => {
            let mut m = Map::new();
            for k in o.keys() {
                let sub: Vec<&Value> = runs.iter().filter_map(|r| r.get(k)).collect();
                if sub.len() != runs.len() {
                    continue;
                }
                match k.as_str() {
                    "value" if sub[0].get("class").is_some() => {
                        *vi += 1;
                        m.insert(k.clone(), json!(format!("{{{{v{}}}}}", *vi)));
                    }
                    "item" | "keys" | "state" | "nth" => {
                        if sub.iter().all(|x| **x == *sub[0]) {
                            m.insert(k.clone(), sub[0].clone());
                        } else {
                            let ty = if sub[0].is_boolean() {
                                "bool"
                            } else if sub[0].is_number() {
                                "int"
                            } else {
                                "enum"
                            };
                            let mut vals: Vec<Value> = vec![];
                            for x in &sub {
                                if !vals.contains(x) {
                                    vals.push((*x).clone());
                                }
                            }
                            let mut spec = json!({"type": ty, "required": true});
                            if ty == "enum" {
                                spec["enum"] = json!(vals
                                    .iter()
                                    .filter_map(|x| x.as_str())
                                    .collect::<Vec<_>>());
                            }
                            if ty == "int" {
                                let ns: Vec<i64> = vals.iter().filter_map(|x| x.as_i64()).collect();
                                spec["min"] = json!(ns.iter().min().copied().unwrap_or(0).min(0));
                                spec["max"] =
                                    json!(ns.iter().max().copied().unwrap_or(100).max(100));
                            }
                            let name = cx.new_param(k, spec);
                            m.insert(k.clone(), json!(format!("{{{{{name}}}}}")));
                        }
                    }
                    "predicate" | "expect" => match link_pred(&sub, cx) {
                        Some(p) => {
                            m.insert(k.clone(), p);
                        }
                        None => cx
                            .dropped
                            .push(format!("{k} of a step (value-dependent, not linkable)")),
                    },
                    _ => {
                        m.insert(k.clone(), build(&sub, cx, vi));
                    }
                }
            }
            Value::Object(m)
        }
        Value::Array(a) => Value::Array(
            (0..a.len())
                .map(|i| {
                    let sub: Vec<&Value> = runs.iter().filter_map(|r| r.get(i)).collect();
                    build(&sub, cx, vi)
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Words of the live document (first Document/Edit node with a value): replayed text recipes (select_text) need a value that
/// really occurs in the target, so alphabetic words are taken from it when present.
fn doc_words(c: &Client, wid: &str) -> Vec<String> {
    let r = c
        .call(&json!({"cmd":"observe","session":"learn","window":wid,"max_nodes":300}))
        .unwrap_or(Value::Null);
    let nodes = r["data"]["nodes"].as_array().cloned().unwrap_or_default();
    // Document nodes first (ribbon combo boxes are also Edit nodes), then the largest Edit value
    let mut cand: Vec<Value> = nodes
        .into_iter()
        .filter(|n| matches!(n["role"].as_str(), Some("Document" | "Edit")))
        .collect();
    cand.sort_by_key(|n| {
        (
            n["role"] != "Document",
            std::cmp::Reverse(n["value"].as_str().map(str::len).unwrap_or(0)),
        )
    });
    for n in cand {
        {
            if let Some(v) = n["value"].as_str() {
                let w: Vec<String> = v
                    .split_whitespace()
                    .filter(|x| x.len() >= 3 && x.chars().all(|c| c.is_alphabetic()))
                    .map(String::from)
                    .collect();
                if !w.is_empty() {
                    return w;
                }
            }
        }
    }
    vec![]
}

fn synth(spec: &Value, run: usize, scratch: &str, words: &[String]) -> Value {
    match spec["type"].as_str().unwrap_or("string") {
        "path" => json!(format!("{}/replay_{}.txt", scratch.replace('\\', "/"), run)),
        "int" => json!(spec["min"].as_i64().unwrap_or(0) + run as i64),
        "bool" => json!(run.is_multiple_of(2)),
        "enum" => {
            let n = spec["enum"].as_array().map(|a| a.len().max(1)).unwrap_or(1);
            spec["enum"][run % n].clone()
        }
        _ if !words.is_empty()
            && spec["description"]
                .as_str()
                .is_some_and(|d| d.ends_with("alpha") || d.ends_with("text")) =>
        {
            json!(words[run % words.len()])
        }
        _ => match spec["description"]
            .as_str()
            .and_then(|d| d.rsplit(' ').next())
            .unwrap_or("text")
        {
            "digits" => json!(format!("{}", 4711 + run)),
            "alpha" => json!(["alpha", "bravo", "charlie"][run % 3]),
            "alnum" => json!(format!("a1b{}", run + 2)),
            _ => json!(format!("learn text {}", run + 1)),
        },
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |k: &str| {
        args.iter()
            .position(|a| a == k)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let Some(audit) = get("--audit") else {
        eprintln!("usage: cua-learn --audit FILE [--out DIR] [--min-runs 2] [--replay [--pipe P] [--scratch DIR] [--replays 2]]");
        std::process::exit(2);
    };
    let out_dir =
        std::path::PathBuf::from(get("--out").unwrap_or_else(|| "skills/candidates".into()));
    let min_runs: usize = get("--min-runs").and_then(|x| x.parse().ok()).unwrap_or(2);
    let text = std::fs::read_to_string(&audit).unwrap_or_else(|e| {
        eprintln!("{audit}: {e}");
        std::process::exit(1)
    });
    let mut groups: BTreeMap<String, (String, Vec<Value>)> = BTreeMap::new();
    let (mut total, mut verified) = (0, 0);
    for l in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(l) else {
            continue;
        };
        if v["ev"] != "program" {
            continue;
        }
        total += 1;
        let Some(class) = v["class"].as_str() else {
            continue;
        };
        if v["verified"] != true || v["shape"].as_array().is_none_or(|a| a.is_empty()) {
            continue;
        }
        verified += 1;
        let sig = format!("{class}\n{}", norm_sig(&v["shape"]));
        groups
            .entry(sig)
            .or_insert_with(|| (class.to_string(), vec![]))
            .1
            .push(v["shape"].clone());
    }
    let mut by_class: BTreeMap<String, BTreeMap<String, Value>> = BTreeMap::new();
    let mut gi = 0;
    for (class, runs) in groups.values() {
        if runs.len() < min_runs {
            continue;
        }
        gi += 1;
        let refs: Vec<&Value> = runs.iter().collect();
        let mut cx = Ctx {
            nruns: runs.len(),
            params: BTreeMap::new(),
            hashes: BTreeMap::new(),
            dropped: vec![],
            n: 0,
        };
        collect_values(&refs, &mut cx, &mut 0);
        let steps = build(&refs, &mut cx, &mut 0);
        let ops: Vec<String> = steps
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|s| s["op"].as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let act = json!({
            "intent": format!("learned recipe from {} runs: {}", cx.nruns, ops.join(" > ")),
            "params": cx.params, "steps": steps,
            "evidence": {"runs": cx.nruns, "dropped": cx.dropped, "source": "audit"}, "promotable": false});
        by_class
            .entry(class.clone())
            .or_default()
            .insert(format!("learned_{gi}"), act);
    }
    let _ = std::fs::create_dir_all(&out_dir);
    let c = Client::new(&get("--pipe").unwrap_or_else(|| "cua-runtime-v2".into()));
    let scratch = get("--scratch").unwrap_or_else(|| "build/learn".into());
    let replays: usize = get("--replays").and_then(|x| x.parse().ok()).unwrap_or(2);
    let do_replay = args.iter().any(|a| a == "--replay");
    let mut summary = vec![];
    for (class, mut acts) in by_class {
        let s: String = class
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect();
        let app = format!("learned_{s}");
        if !safe_name(&app) {
            continue;
        }
        if do_replay {
            let _ = std::fs::create_dir_all(&scratch);
            let win = c
                .windows()
                .ok()
                .and_then(|ws| ws.into_iter().find(|w| w["class_name"] == class.as_str()));
            for (name, act) in acts.iter_mut() {
                let Some(w) = &win else {
                    act["evidence"]["replay"] = json!({"error": "no running window of this class"});
                    continue;
                };
                let wid = w["id"]
                    .as_str()
                    .map(String::from)
                    .unwrap_or_else(|| format!("w{}", w["hwnd"]));
                let doc = json!({"schema":1,"app":"x","version":0,"window":{"title_contains":""},"actions":{name.clone(): act.clone()}});
                let one = match AppSkill::parse(&doc.to_string()) {
                    Ok(s) => s,
                    Err(e) => {
                        act["evidence"]["replay"] = json!({"error": e});
                        continue;
                    }
                };
                let (mut ok, mut fg, mut statuses) = (0usize, 0usize, vec![]);
                for run in 0..replays {
                    let words = doc_words(&c, &wid);
                    let params: Map<String, Value> = act["params"]
                        .as_object()
                        .map(|o| {
                            o.iter()
                                .map(|(k, s)| (k.clone(), synth(s, run, &scratch, &words)))
                                .collect()
                        })
                        .unwrap_or_default();
                    let mut body = match one.render(name, &Value::Object(params)) {
                        Ok(b) => b,
                        Err(e) => {
                            statuses.push(json!(format!("render: {e}")));
                            continue;
                        }
                    };
                    body["on_failure"] = json!("stop_and_report");
                    match c.run(&wid, "learn", &body) {
                        Ok(r) => {
                            let st = r["status"].as_str().unwrap_or("?").to_string();
                            if st == "verified_success" {
                                ok += 1;
                            }
                            fg += r["steps"]
                                .as_array()
                                .map(|a| a.iter().filter(|s| s["foreground"] == true).count())
                                .unwrap_or(0);
                            statuses.push(if st == "verified_success" {
                                json!(st)
                            } else {
                                json!(format!("{st}: {}", r["reason"].as_str().unwrap_or("")))
                            });
                        }
                        Err(e) => statuses.push(json!(e)),
                    }
                }
                act["evidence"]["replay"] = json!({"runs": replays, "verified": ok, "foreground_steps": fg, "statuses": statuses});
                act["promotable"] = json!(replays >= 2 && ok == replays && fg == 0);
            }
        }
        let skill = json!({"schema":1,"app":app,"version":0,"description":"CANDIDATES learned by cua-learn",
            "window":{"title_contains":"","class_name":class},"source":{"tool":"cua-learn","audit":audit},"actions":acts});
        let path = out_dir.join(format!("{app}.json"));
        std::fs::write(&path, serde_json::to_string_pretty(&skill).unwrap()).expect("write");
        let prom = skill["actions"]
            .as_object()
            .map(|o| o.values().filter(|a| a["promotable"] == true).count())
            .unwrap_or(0);
        summary.push(json!({"file": path.display().to_string(), "recipes": skill["actions"].as_object().map(|o| o.len()), "promotable": prom}));
    }
    println!(
        "{}",
        json!({"programs": total, "verified_with_shape": verified, "files": summary})
    );
}
