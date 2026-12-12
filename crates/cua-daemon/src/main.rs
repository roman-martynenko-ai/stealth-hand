use cua_daemon::exec::Core;
use cua_daemon::server::serve;
use cua_daemon::worker::ProcessBackend;
use cua_uia::winutil;
use std::sync::Arc;

fn main() {
    if std::env::args()
        .nth(1)
        .is_some_and(|a| a == "--version" || a == "-V")
    {
        println!("cua-daemon {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    cua_uia::fgwatch::start();
    let restored = cua_uia::bgmsg::recover_journal();
    if restored > 0 {
        eprintln!("noact journal: restored {restored} window style(s) left by a previous run");
    }
    let mut pipe = r"\\.\pipe\cua-runtime-v2".to_string();
    let mut audit: Option<String> = None;
    let mut fault = false;
    let mut worker = ProcessBackend::default_worker_path();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--pipe" => pipe = args.next().expect("--pipe NAME"),
            "--audit" => audit = args.next(),
            "--worker" => worker = args.next().expect("--worker PATH").into(),
            "--fault-injection" => fault = true,
            other => {
                eprintln!("unknown argument {other}");
                std::process::exit(2);
            }
        }
    }
    if !pipe.starts_with(r"\\.\pipe\") {
        pipe = format!(r"\\.\pipe\{pipe}");
    }
    let core = Core::new(
        ProcessBackend::new(worker.clone()),
        fault,
        Box::new(|h| {
            let hw = winutil::hwnd_of(h);
            winutil::window_exists(hw).then(|| winutil::window_info(hw))
        }),
        Box::new(winutil::process_creation_time),
    )
    .with_foreground(
        // owner 11.12: foreground allowed by default (marked in every result); CUA_ALLOW_FOREGROUND=0 turns it off
        !std::env::var("CUA_ALLOW_FOREGROUND")
            .is_ok_and(|v| matches!(v.trim(), "0" | "false" | "FALSE" | "False" | "off")),
    )
    .with_activate(Box::new(|h| winutil::bring_to_front(winutil::hwnd_of(h))))
    .with_capture(Box::new(|h, settle| {
        // WGC of this one window: works when covered, never activates it (privacy: only the target's own pixels)
        cua_vision::winview::shoot_window(h, settle).map(|s| cua_daemon::view::Captured {
            image: s.image,
            origin: s.origin,
            backend: s.backend,
        })
    }))
    .with_observer(ProcessBackend::new(worker))
    .with_consent(
        cua_protocol::consent::Store::from_env(),
        Box::new(winutil::process_image),
        Box::new(winutil::target_more_privileged),
    )
    .with_learn(
        cua_protocol::adaptive::Learn::from_env(),
        !std::env::var("CUA_PROBE").is_ok_and(|v| matches!(v.trim(), "0" | "off")),
    );
    if let Some(p) = audit {
        match std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&p)
        {
            Ok(f) => *core.audit.lock().unwrap() = Some(f),
            Err(e) => {
                eprintln!("audit open failed: {e}");
                std::process::exit(2);
            }
        }
    }
    if let Err(e) = serve(Arc::new(core), &pipe) {
        eprintln!("serve failed: {e}");
        std::process::exit(1);
    }
}
