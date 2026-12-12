//! Real MCP client (rmcp) driving the cua-mcp binary over stdio: initialize -> tools/list -> call -> cancel.
use rmcp::{
    model::{CallToolRequest, CallToolRequestParams, ClientRequest},
    service::PeerRequestOptions,
    transport::{ConfigureCommandExt, TokioChildProcess},
    ServiceExt,
};
use std::time::{Duration, Instant};

fn cmd(skills: &std::path::Path) -> tokio::process::Command {
    tokio::process::Command::new(env!("CARGO_BIN_EXE_cua-mcp")).configure(|c| {
        c.env(
            "CUA_PIPE",
            format!("cua-test-nonexistent-{}", std::process::id()),
        );
        c.env("CUA_SKILLS", skills);
        c.env("CUA_NO_AUTOSTART", "1");
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn initialize_list_call_cancel() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("cua-mcp-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let client = ().serve(TokioChildProcess::new(cmd(&dir))?).await?; // initialize + initialized
    let info = client.peer_info().expect("server info after handshake");
    assert_eq!(
        info.server_info.as_ref().map(|i| i.name.as_str()),
        Some("cua")
    );
    assert_eq!(
        info.server_info.as_ref().map(|i| i.version.as_str()),
        Some(env!("CARGO_PKG_VERSION"))
    );
    assert!(info.capabilities.tools.is_some());

    let tools = client.list_all_tools().await?;
    let names: Vec<String> = tools.iter().map(|t| t.name.to_string()).collect();
    assert_eq!(names.len(), 10, "{names:?}");
    for hidden in ["allow", "revoke", "shutdown"] {
        assert!(
            !names.iter().any(|n| n.contains(hidden)),
            "admin op exposed: {hidden}"
        );
    }

    // call: skill list needs no daemon
    let args = serde_json::json!({"action": "list"});
    let r = client
        .call_tool(
            CallToolRequestParams::new("cua_skill")
                .with_arguments(args.as_object().unwrap().clone()),
        )
        .await?;
    assert_ne!(r.is_error, Some(true));
    let text = format!("{:?}", r.content);
    assert!(text.contains("skills"), "{text}");

    // unknown tool -> protocol error, not success
    assert!(client
        .call_tool(CallToolRequestParams::new("cua_shutdown"))
        .await
        .is_err());

    // cancel: cua_status blocks ~5 s trying to reach a daemon that does not exist; cancel it and the server must stay responsive
    let req = CallToolRequestParams::new("cua_status");
    let h = client
        .send_cancellable_request(
            ClientRequest::CallToolRequest(CallToolRequest::new(req)),
            PeerRequestOptions::no_options(),
        )
        .await?;
    tokio::time::sleep(Duration::from_millis(150)).await;
    let t = Instant::now();
    h.cancel(Some("test".into())).await?;
    let again = client.list_all_tools().await?;
    assert_eq!(again.len(), 10);
    assert!(
        t.elapsed() < Duration::from_secs(2),
        "server not responsive after cancel: {:?}",
        t.elapsed()
    );

    client.cancel().await?;
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
