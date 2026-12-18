//! Optional real-network smoke tests.
//!
//! Ignored by default so `cargo test` stays offline. Each test reads its endpoint and
//! credentials from environment variables and exercises the same client code paths the
//! mock end-to-end tests cover:
//!
//! ```text
//! # AI gateway (OpenAI-compatible /models + SSE chat)
//! RUNENOTE_SMOKE_AI_URL=http://127.0.0.1:3435/v1 \
//! RUNENOTE_SMOKE_AI_KEY=... RUNENOTE_SMOKE_AI_MODEL=<model-name> \
//!   cargo test --bin runenote -- --ignored real_ai_gateway_smoke --nocapture
//!
//! # S3-compatible storage (R2 / MinIO / SeaweedFS ...)
//! RUNENOTE_SMOKE_S3_ENDPOINT=https://<account>.r2.cloudflarestorage.com \
//! RUNENOTE_SMOKE_S3_REGION=auto RUNENOTE_SMOKE_S3_BUCKET=... RUNENOTE_SMOKE_S3_PREFIX=smoke/ \
//! RUNENOTE_SMOKE_S3_ACCESS_KEY=... RUNENOTE_SMOKE_S3_SECRET_KEY=... \
//!   cargo test --bin runenote -- --ignored real_s3_smoke --nocapture
//!
//! # Telegram bot
//! RUNENOTE_SMOKE_TG_TOKEN=... RUNENOTE_SMOKE_TG_CHAT_ID=... \
//!   cargo test --bin runenote -- --ignored real_telegram_smoke --nocapture
//! ```

use std::time::{Duration, Instant};

fn env_required(name: &str) -> String {
    match std::env::var(name) {
        Ok(v) if !v.trim().is_empty() => v,
        _ => panic!("missing env {name} (see smoke_tests.rs header)"),
    }
}

/// OpenAI-compatible gateway: `GET /models` + streaming chat completion.
#[test]
#[ignore = "needs RUNENOTE_SMOKE_AI_URL / RUNENOTE_SMOKE_AI_KEY / RUNENOTE_SMOKE_AI_MODEL"]
fn real_ai_gateway_smoke() {
    let url = env_required("RUNENOTE_SMOKE_AI_URL");
    let key = env_required("RUNENOTE_SMOKE_AI_KEY");
    let model = env_required("RUNENOTE_SMOKE_AI_MODEL");

    let models = crate::ai::test_models(&url, &key).expect("GET /models failed");
    assert!(!models.is_empty(), "gateway returned no models");

    let body = crate::ai::build_request(
        &model,
        "You are a terse assistant.",
        &[],
        "Reply with exactly: pong",
        4096,
        crate::ai::DEFAULT_TEMPERATURE,
    );
    let task = crate::ai::spawn_chat(url, key, body);
    let deadline = Instant::now() + Duration::from_secs(180);
    loop {
        {
            let t = task.lock().unwrap();
            if t.done {
                assert!(t.error.is_none(), "stream error: {:?}", t.error);
                assert!(!t.delta.trim().is_empty(), "empty stream delta");
                eprintln!(
                    "real_ai_gateway_smoke: ok ({} models, delta={:?})",
                    models.len(),
                    crate::ai::truncate_chars(t.delta.trim(), 60)
                );
                break;
            }
        }
        assert!(Instant::now() < deadline, "AI stream timed out after 180s");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// S3-compatible storage: ListObjectsV2 / PUT / GET, then one real `sync_vault` round
/// (upload on round 1, skip on round 2). Requires a scratch bucket/prefix.
#[test]
#[ignore = "needs RUNENOTE_SMOKE_S3_ENDPOINT / _BUCKET / _ACCESS_KEY / _SECRET_KEY (and optional _REGION / _PREFIX)"]
fn real_s3_smoke() {
    let cfg = crate::state::SyncConfig {
        enabled: true,
        endpoint: env_required("RUNENOTE_SMOKE_S3_ENDPOINT"),
        region: std::env::var("RUNENOTE_SMOKE_S3_REGION").unwrap_or_else(|_| "auto".into()),
        bucket: env_required("RUNENOTE_SMOKE_S3_BUCKET"),
        prefix: std::env::var("RUNENOTE_SMOKE_S3_PREFIX").unwrap_or_else(|_| "smoke/".into()),
        access_key: env_required("RUNENOTE_SMOKE_S3_ACCESS_KEY"),
        secret_key: env_required("RUNENOTE_SMOKE_S3_SECRET_KEY"),
        delete_remote: false,
        ..crate::state::SyncConfig::default()
    };
    let client = crate::sync::S3Client::from_config(&cfg);

    let before = client.list_objects(100).expect("ListObjectsV2 failed");

    // Raw object round trip.
    let rel = format!(
        "smoke-{}-{}.md",
        std::process::id(),
        crate::sync::now_stamp()
    );
    let payload = format!(
        "# smoke\n\nwritten by runenote real_s3_smoke at {}\n",
        crate::sync::now_stamp()
    );
    client.put_object(&rel, payload.as_bytes()).expect("PUT failed");
    let got = client.get_object(&rel).expect("GET failed");
    assert_eq!(String::from_utf8_lossy(&got), payload);
    let after = client.list_objects(100).expect("ListObjectsV2 (after PUT) failed");
    assert!(after.iter().any(|o| o.rel == rel), "uploaded object missing from listing");

    // One real sync_vault pass over a temp vault (distinct rel from the raw round trip above,
    // otherwise round 1 would legitimately skip it as already in sync).
    let sync_rel = format!(
        "sync-smoke-{}-{}.md",
        std::process::id(),
        crate::sync::now_stamp()
    );
    let vault = std::env::temp_dir().join(format!("runenote-s3-smoke-vault-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&vault);
    std::fs::create_dir_all(&vault).unwrap();
    std::fs::write(vault.join(&sync_rel), &payload).unwrap();
    let mut manifest = crate::sync::SyncManifest::default();
    let r1 = crate::sync::sync_vault(&vault, &client, &mut manifest, "20261218-000001")
        .expect("sync_vault round 1 failed");
    assert_eq!(r1.errors.len(), 0, "round 1 errors: {:?}", r1.errors);
    assert!(r1.uploaded >= 1, "round 1 uploaded {}", r1.uploaded);
    let r2 = crate::sync::sync_vault(&vault, &client, &mut manifest, "20261218-000002")
        .expect("sync_vault round 2 failed");
    assert_eq!(r2.uploaded, 0, "round 2 should skip unchanged files");
    assert!(r2.skipped >= 1, "round 2 skipped {}", r2.skipped);

    let _ = std::fs::remove_dir_all(&vault);
    eprintln!(
        "real_s3_smoke: ok (listed before={} after={}, round1 ↑{} round2 ~{})",
        before.len(),
        after.len(),
        r1.uploaded,
        r2.skipped
    );
}

/// Telegram Bot API: one `sendMessage` to the configured chat.
#[test]
#[ignore = "needs RUNENOTE_SMOKE_TG_TOKEN / RUNENOTE_SMOKE_TG_CHAT_ID"]
fn real_telegram_smoke() {
    let token = env_required("RUNENOTE_SMOKE_TG_TOKEN");
    let chat = env_required("RUNENOTE_SMOKE_TG_CHAT_ID");
    let msg = format!("RuneNote 真实 TG 烟测 ✅ {}", crate::sync::now_stamp());
    crate::notify::send_message(&crate::state::NotifyConfig::api_base(), &token, &chat, &msg)
        .expect("Telegram sendMessage failed");
    eprintln!("real_telegram_smoke: ok");
}
