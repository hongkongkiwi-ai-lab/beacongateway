//! End-to-end integration tests for `beacongw-wasm`:
//! - Native WIT MCP provider (`beacongw:mcp/provider@0.1.0`) + full `rmcp` client/server handshake
//! - Native WIT gateway hooks (`beacongw:gateway/hook@0.1.0`): Allow, Rewrite, Deny, Pass, chain
//! - Epoch interruption timeout on infinite-loop WASM plugins
//! - SHA-256 verification and disk artifact caching

use beacongw_core::domain::WasmCapabilities;
use beacongw_wasm::{
    AfterDecision, BeforeDecision, CallContext, CompiledArtifact, ResponseContext, WasmEngine,
    WasmError, WasmHookChain, WasmHookPlugin, WasmPluginMode, WasmProviderPlugin,
};
use rmcp::model::CallToolRequestParams;
use rmcp::ServiceExt;
use std::collections::HashMap;
use std::sync::Arc;

/// Component Model WAT implementing `beacongw:mcp/provider@0.1.0`:
/// - `list-tools` -> Ok([ToolDef { name: "ping", description: Some("Ping"), input_schema_json: "{}" }])
/// - `call-tool` -> Ok(ToolResult { content: "pong", is_error: false })
/// - `list-resources` -> Ok([])
/// - `read-resource` -> Ok("hello-resource")
const MCP_PROVIDER_WAT: &str = r#"
(component
  (core module $m
    (memory (export "memory") 1)
    (global $bump (mut i32) (i32.const 1024))

    (data (i32.const 64) "ping")
    (data (i32.const 80) "Ping")
    (data (i32.const 96) "{}")
    (data (i32.const 112) "pong")
    (data (i32.const 128) "hello-resource")

    ;; Canonical ABI realloc
    (func (export "cabi_realloc") (param $orig i32) (param $orig_len i32) (param $align i32) (param $new_len i32) (result i32)
      (local $ptr i32)
      (local.set $ptr (global.get $bump))
      (global.set $bump (i32.add (local.get $ptr) (i32.and (i32.add (local.get $new_len) (i32.const 7)) (i32.const -8))))
      (local.get $ptr)
    )

    ;; list-tools() -> result<list<tool-def>, string>
    ;; tool-def layout (28 bytes, align 4):
    ;;   0: name ptr (u32), 4: name len (u32)
    ;;   8: description discriminant (u8, pad to 12), 12: desc ptr (u32), 16: desc len (u32)
    ;;   20: input_schema_json ptr (u32), 24: input_schema_json len (u32)
    ;; result<list<tool-def>, string> retptr (12 bytes):
    ;;   0: tag (0=ok), 4: list ptr, 8: list len
    (func (export "list-tools") (result i32)
      ;; Write 1 tool-def at 256
      (i32.store (i32.const 256) (i32.const 64))  ;; name = "ping"
      (i32.store (i32.const 260) (i32.const 4))
      (i32.store8 (i32.const 264) (i32.const 1)) ;; Some(...)
      (i32.store (i32.const 268) (i32.const 80))  ;; description = "Ping"
      (i32.store (i32.const 272) (i32.const 4))
      (i32.store (i32.const 276) (i32.const 96))  ;; input-schema-json = "{}"
      (i32.store (i32.const 280) (i32.const 2))
      ;; Write result at 320
      (i32.store8 (i32.const 320) (i32.const 0)) ;; Ok
      (i32.store (i32.const 324) (i32.const 256))
      (i32.store (i32.const 328) (i32.const 1))
      (i32.const 320)
    )

    ;; call-tool(name_ptr, name_len, args_ptr, args_len) -> result<tool-result, string>
    ;; tool-result layout (12 bytes): 0: content ptr, 4: content len, 8: is_error (u8)
    ;; result retptr (16 bytes): 0: tag (0=ok), 4: content ptr, 8: content len, 12: is_error
    (func (export "call-tool") (param i32 i32 i32 i32) (result i32)
      (i32.store8 (i32.const 352) (i32.const 0))  ;; Ok
      (i32.store (i32.const 356) (i32.const 112)) ;; "pong"
      (i32.store (i32.const 360) (i32.const 4))
      (i32.store8 (i32.const 364) (i32.const 0))  ;; is_error = false
      (i32.const 352)
    )

    ;; list-resources() -> result<list<resource-def>, string>
    (func (export "list-resources") (result i32)
      (i32.store8 (i32.const 384) (i32.const 0)) ;; Ok
      (i32.store (i32.const 388) (i32.const 0))
      (i32.store (i32.const 392) (i32.const 0))
      (i32.const 384)
    )

    ;; read-resource(uri_ptr, uri_len) -> result<string, string>
    (func (export "read-resource") (param i32 i32) (result i32)
      (i32.store8 (i32.const 416) (i32.const 0))  ;; Ok
      (i32.store (i32.const 420) (i32.const 128)) ;; "hello-resource"
      (i32.store (i32.const 424) (i32.const 14))
      (i32.const 416)
    )
  )

  (core instance $i (instantiate $m))

  (type $tool-def (record
    (field "name" string)
    (field "description" (option string))
    (field "input-schema-json" string)
  ))
  (type $resource-def (record
    (field "uri" string)
    (field "name" string)
    (field "description" (option string))
    (field "mime-type" (option string))
  ))
  (type $tool-result (record
    (field "content" string)
    (field "is-error" bool)
  ))

  (func $list-tools (result (result (list $tool-def) (error string)))
    (canon lift (core func $i "list-tools") (memory $i "memory") (realloc (func $i "cabi_realloc")))
  )
  (func $call-tool (param "name" string) (param "arguments-json" string) (result (result $tool-result (error string)))
    (canon lift (core func $i "call-tool") (memory $i "memory") (realloc (func $i "cabi_realloc")))
  )
  (func $list-resources (result (result (list $resource-def) (error string)))
    (canon lift (core func $i "list-resources") (memory $i "memory") (realloc (func $i "cabi_realloc")))
  )
  (func $read-resource (param "uri" string) (result (result string (error string)))
    (canon lift (core func $i "read-resource") (memory $i "memory") (realloc (func $i "cabi_realloc")))
  )

  (instance $provider
    (export "tool-def" (type $tool-def))
    (export "resource-def" (type $resource-def))
    (export "tool-result" (type $tool-result))
    (export "list-tools" (func $list-tools))
    (export "call-tool" (func $call-tool))
    (export "list-resources" (func $list-resources))
    (export "read-resource" (func $read-resource))
  )
  (export "beacongw:mcp/provider@0.1.0" (instance $provider))
)
"#;

/// Build a `beacongw:gateway/hook@0.1.0` Component Model WAT where `before-call` returns:
/// - mode 0: Allow
/// - mode 1: Rewrite(`{"rewritten":true}`)
/// - mode 2: Deny(`blocked by policy`)
/// - mode 3: Infinite loop (for epoch timeout testing)
///
/// `after-call` returns Rewrite(`[REDACTED]`) when `after_rewrite` is true, else Pass.
fn make_hook_wat(before_mode: u8, after_rewrite: bool) -> String {
    let before_body = match before_mode {
        0 => {
            r#"
      (i32.store8 (i32.const 256) (i32.const 0)) ;; Ok
      (i32.store8 (i32.const 260) (i32.const 0)) ;; Allow
      (i32.const 256)"#
        }
        1 => {
            r#"
      (i32.store8 (i32.const 256) (i32.const 0))  ;; Ok
      (i32.store8 (i32.const 260) (i32.const 1))  ;; Rewrite
      (i32.store (i32.const 264) (i32.const 64))  ;; "{\"rewritten\":true}"
      (i32.store (i32.const 268) (i32.const 18))
      (i32.const 256)"#
        }
        2 => {
            r#"
      (i32.store8 (i32.const 256) (i32.const 0))  ;; Ok
      (i32.store8 (i32.const 260) (i32.const 2))  ;; Deny
      (i32.store (i32.const 264) (i32.const 96))  ;; "blocked by policy"
      (i32.store (i32.const 268) (i32.const 17))
      (i32.const 256)"#
        }
        _ => {
            r#"
      (loop $spin
        (br $spin)
      )
      (i32.const 256)"#
        }
    };

    let after_body = if after_rewrite {
        r#"
      (i32.store8 (i32.const 320) (i32.const 0))   ;; Ok
      (i32.store8 (i32.const 324) (i32.const 1))   ;; Rewrite
      (i32.store (i32.const 328) (i32.const 128))  ;; "[REDACTED]"
      (i32.store (i32.const 332) (i32.const 10))
      (i32.const 320)"#
    } else {
        r#"
      (i32.store8 (i32.const 320) (i32.const 0))   ;; Ok
      (i32.store8 (i32.const 324) (i32.const 0))   ;; Pass
      (i32.const 320)"#
    };

    format!(
        r#"
(component
  (core module $m
    (memory (export "memory") 1)
    (global $bump (mut i32) (i32.const 1024))

    (data (i32.const 64) "{{\"rewritten\":true}}")
    (data (i32.const 96) "blocked by policy")
    (data (i32.const 128) "[REDACTED]")

    (func (export "cabi_realloc") (param i32 i32 i32 i32) (result i32)
      (local $ptr i32)
      (local.set $ptr (global.get $bump))
      (global.set $bump (i32.add (local.get $ptr) (i32.and (i32.add (local.get 3) (i32.const 7)) (i32.const -8))))
      (local.get $ptr)
    )

    ;; before-call(space_p, space_l, srv_p, srv_l, tool_p, tool_l, args_p, args_l) -> retptr
    (func (export "before-call") (param i32 i32 i32 i32 i32 i32 i32 i32) (result i32)
      {before_body}
    )

    ;; after-call(space_p, space_l, srv_p, srv_l, tool_p, tool_l, content_p, content_l, is_err) -> retptr
    (func (export "after-call") (param i32 i32 i32 i32 i32 i32 i32 i32 i32) (result i32)
      {after_body}
    )
  )

  (core instance $i (instantiate $m))

  (type $call-context (record
    (field "space-id" string)
    (field "server-id" string)
    (field "tool-name" string)
    (field "arguments-json" string)
  ))
  (type $before-decision (variant
    (case "allow")
    (case "rewrite" string)
    (case "deny" string)
  ))
  (type $response-context (record
    (field "space-id" string)
    (field "server-id" string)
    (field "tool-name" string)
    (field "content" string)
    (field "is-error" bool)
  ))
  (type $after-decision (variant
    (case "pass")
    (case "rewrite" string)
  ))

  (func $before-call (param "ctx" $call-context) (result (result $before-decision (error string)))
    (canon lift (core func $i "before-call") (memory $i "memory") (realloc (func $i "cabi_realloc")))
  )
  (func $after-call (param "ctx" $response-context) (result (result $after-decision (error string)))
    (canon lift (core func $i "after-call") (memory $i "memory") (realloc (func $i "cabi_realloc")))
  )

  (instance $hook
    (export "call-context" (type $call-context))
    (export "before-decision" (type $before-decision))
    (export "response-context" (type $response-context))
    (export "after-decision" (type $after-decision))
    (export "before-call" (func $before-call))
    (export "after-call" (func $after-call))
  )
  (export "beacongw:gateway/hook@0.1.0" (instance $hook))
)
"#
    )
}

#[tokio::test]
async fn native_wit_mcp_provider_end_to_end_rmcp_handshake() {
    let engine = Arc::new(WasmEngine::new(None).expect("engine init"));
    let artifact = engine
        .load_bytes(MCP_PROVIDER_WAT.as_bytes(), None)
        .expect("compile provider WAT");
    assert_eq!(
        engine.detect_mode(&artifact).expect("detect mode"),
        WasmPluginMode::NativeProvider
    );

    let component = match artifact {
        CompiledArtifact::Component { component, .. } => component,
        _ => panic!("expected Component"),
    };
    let plugin = WasmProviderPlugin::new(
        Arc::clone(&engine),
        &component,
        "test-wasm-mcp",
        HashMap::new(),
        WasmCapabilities::default(),
    )
    .expect("create provider plugin");

    // 1. Direct WIT calls
    let tools = plugin.list_tools().await.expect("list_tools");
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "ping");
    assert_eq!(tools[0].description.as_deref(), Some("Ping"));

    let call_res = plugin.call_tool("ping", "{}").await.expect("call_tool");
    assert_eq!(call_res.content, "pong");
    assert!(!call_res.is_error);

    let res_text = plugin
        .read_resource("wasm://test")
        .await
        .expect("read_resource");
    assert_eq!(res_text, "hello-resource");

    // 2. Full rmcp client <-> WasmMcpServerHandler in-process duplex handshake
    let transport = plugin.spawn_in_process_mcp_transport();
    let client = ().serve(transport).await.expect("rmcp client handshake");

    let listed = client.list_all_tools().await.expect("mcp tools/list");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name.as_ref(), "ping");

    let called = client
        .call_tool(CallToolRequestParams::new("ping"))
        .await
        .expect("mcp tools/call");
    assert_eq!(called.is_error, Some(false));
    let text = serde_json::to_value(&called.content).unwrap();
    assert_eq!(text[0]["text"], "pong");

    client.cancel().await.expect("client shutdown");
}

#[tokio::test]
async fn gateway_hook_allow_rewrite_deny_and_chain() {
    let engine = Arc::new(WasmEngine::new(None).expect("engine init"));

    let load_hook = |name: &str, before_mode: u8, after_rewrite: bool| {
        let wat = make_hook_wat(before_mode, after_rewrite);
        let art = engine
            .load_bytes(wat.as_bytes(), None)
            .expect("compile hook");
        assert_eq!(
            engine.detect_mode(&art).unwrap(),
            WasmPluginMode::GatewayHook
        );
        let comp = match art {
            CompiledArtifact::Component { component, .. } => component,
            _ => panic!("expected Component"),
        };
        WasmHookPlugin::new(
            Arc::clone(&engine),
            &comp,
            name,
            HashMap::new(),
            WasmCapabilities::default(),
        )
        .expect("create hook")
    };

    let allow_hook = load_hook("allow", 0, false);
    let rewrite_hook = load_hook("rewrite", 1, true);
    let deny_hook = load_hook("deny", 2, false);

    let ctx = CallContext {
        space_id: "default".into(),
        server_id: "github".into(),
        tool_name: "create_issue".into(),
        arguments_json: "{}".into(),
    };

    // Chain: allow -> rewrite => Rewrite("{\"rewritten\":true}")
    let chain = WasmHookChain::new(vec![allow_hook.clone(), rewrite_hook.clone()]);
    match chain.run_before(ctx.clone()).await.expect("run_before") {
        BeforeDecision::Rewrite(new_args) => assert_eq!(new_args, r#"{"rewritten":true}"#),
        other => panic!("expected Rewrite, got {:?}", other),
    }

    // Chain: rewrite -> deny => Deny("blocked by policy")
    let deny_chain = WasmHookChain::new(vec![rewrite_hook.clone(), deny_hook]);
    match deny_chain.run_before(ctx).await.expect("run_before") {
        BeforeDecision::Deny(reason) => assert_eq!(reason, "blocked by policy"),
        other => panic!("expected Deny, got {:?}", other),
    }

    // After-call chain: allow(Pass) -> rewrite(Rewrite("[REDACTED]"))
    let resp_ctx = ResponseContext {
        space_id: "default".into(),
        server_id: "github".into(),
        tool_name: "create_issue".into(),
        content: "secret token sk-123".into(),
        is_error: false,
    };
    match chain.run_after(resp_ctx).await.expect("run_after") {
        AfterDecision::Rewrite(redacted) => assert_eq!(redacted, "[REDACTED]"),
        other => panic!("expected Rewrite, got {:?}", other),
    }
}

#[tokio::test]
async fn epoch_timeout_terminates_infinite_loop_plugin() {
    let engine = Arc::new(WasmEngine::new(None).expect("engine init"));
    let wat = make_hook_wat(3, false); // infinite loop
    let art = engine
        .load_bytes(wat.as_bytes(), None)
        .expect("compile loop hook");
    let comp = match art {
        CompiledArtifact::Component { component, .. } => component,
        _ => panic!("expected Component"),
    };

    let caps = WasmCapabilities {
        timeout_ms: 150,
        ..WasmCapabilities::default()
    };
    let hook = WasmHookPlugin::new(Arc::clone(&engine), &comp, "spin", HashMap::new(), caps)
        .expect("create spin hook");

    let start = std::time::Instant::now();
    let err = hook
        .before_call(&CallContext {
            space_id: "default".into(),
            server_id: "srv".into(),
            tool_name: "t".into(),
            arguments_json: "{}".into(),
        })
        .await
        .expect_err("infinite loop must time out");
    let elapsed = start.elapsed();

    assert!(
        matches!(err, WasmError::Timeout(150)),
        "expected WasmError::Timeout(150), got: {:?}",
        err
    );
    assert!(
        elapsed < std::time::Duration::from_secs(2),
        "timeout took too long: {:?}",
        elapsed
    );
}

#[tokio::test]
async fn load_file_verifies_sha256_and_caches() {
    let dir = tempfile::tempdir().expect("tempdir");
    let wasm_path = dir.path().join("provider.wat");
    std::fs::write(&wasm_path, MCP_PROVIDER_WAT).expect("write wat");

    let engine = WasmEngine::new(Some(&dir.path().join("cache"))).expect("engine");
    let art = engine
        .load_file(&wasm_path, None)
        .expect("load without sha256");
    let good_sha = art.sha256().to_string();

    // Matching SHA-256 hits cache and succeeds
    let art2 = engine
        .load_file(&wasm_path, Some(&good_sha))
        .expect("load with valid sha256");
    assert_eq!(art2.sha256(), good_sha);

    // Mismatched SHA-256 fails
    let bad_sha = "0".repeat(64);
    let err = engine
        .load_file(&wasm_path, Some(&bad_sha))
        .expect_err("mismatched sha256 must fail");
    assert!(matches!(err, WasmError::Sha256Mismatch { .. }));
}
