//! B4-ai-confirm performance probe (temporary; only exists in the /tmp copy).
//!
//! Declared as `#[cfg(test)] #[path = "perf_b4_probe.rs"] mod perf_b4_probe;`
//! inside `src/state.rs`, so it is a child of the `state` module and can use the
//! same private surface the normal state tests use. Nothing here is part of the
//! shipped app: it only measures the existing code paths.
#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rune::Tx;
use rune_kit::Kit;

use super::{AppState, EditorMode, RightTab};
use crate::ai::AiMessage;
use crate::view::right_panel;

// ---------------------------------------------------------------------------
// Counting allocator: allocation count / bytes / peak live bytes per scenario
// ---------------------------------------------------------------------------

struct CountingAlloc;

static ENABLED: AtomicBool = AtomicBool::new(false);
static ALLOCS: AtomicUsize = AtomicUsize::new(0);
static ALLOC_BYTES: AtomicUsize = AtomicUsize::new(0);
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            let live = LIVE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            if ENABLED.load(Ordering::Relaxed) {
                ALLOCS.fetch_add(1, Ordering::Relaxed);
                ALLOC_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
                PEAK.fetch_max(live, Ordering::Relaxed);
            }
        }
        ptr
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new_ptr = unsafe { System.realloc(ptr, layout, new_size) };
        if !new_ptr.is_null() {
            LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
            let live = LIVE.fetch_add(new_size, Ordering::Relaxed) + new_size;
            if ENABLED.load(Ordering::Relaxed) {
                ALLOCS.fetch_add(1, Ordering::Relaxed);
                ALLOC_BYTES.fetch_add(new_size.saturating_sub(layout.size()), Ordering::Relaxed);
                PEAK.fetch_max(live, Ordering::Relaxed);
            }
        }
        new_ptr
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

#[derive(Clone, Copy)]
struct Snap {
    allocs: usize,
    bytes: usize,
    peak: usize,
}

fn measure<T>(label: &str, f: impl FnOnce() -> T) -> (T, Snap) {
    let base = LIVE.load(Ordering::Relaxed);
    ALLOCS.store(0, Ordering::Relaxed);
    ALLOC_BYTES.store(0, Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    ENABLED.store(true, Ordering::Relaxed);
    let t0 = Instant::now();
    let out = f();
    let elapsed = t0.elapsed();
    ENABLED.store(false, Ordering::Relaxed);
    let snap = Snap {
        allocs: ALLOCS.load(Ordering::Relaxed),
        bytes: ALLOC_BYTES.load(Ordering::Relaxed),
        peak: PEAK.load(Ordering::Relaxed).saturating_sub(base),
    };
    println!(
        "PERF|{label}|{:.3}ms|allocs={}|alloc_bytes={}|peak_live={}|live_after={}|rss_kb={}|hwm_kb={}",
        elapsed.as_secs_f64() * 1000.0,
        snap.allocs,
        snap.bytes,
        snap.peak,
        LIVE.load(Ordering::Relaxed).saturating_sub(base),
        mem_kb("VmRSS:"),
        mem_kb("VmHWM:"),
    );
    (out, snap)
}

fn mem_kb(field: &str) -> u64 {
    fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with(field))
                .and_then(|l| l.split_whitespace().nth(1).and_then(|v| v.parse().ok()))
        })
        .unwrap_or(0)
}

fn reset_hwm() {
    let _ = fs::write("/proc/self/clear_refs", "5");
}

// ---------------------------------------------------------------------------
// Minimal mock SSE server (counts hits and request bytes)
// ---------------------------------------------------------------------------

struct MockServer {
    addr: SocketAddr,
    hits: Arc<AtomicUsize>,
    req_bytes: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn find_subslice(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn read_request(stream: &mut TcpStream) -> usize {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let mut buf = [0u8; 65536];
    let mut head: Vec<u8> = Vec::new();
    loop {
        let n = stream.read(&mut buf).unwrap_or(0);
        if n == 0 {
            return head.len();
        }
        head.extend_from_slice(&buf[..n]);
        if let Some(pos) = find_subslice(&head, b"\r\n\r\n") {
            let header = String::from_utf8_lossy(&head[..pos]).to_ascii_lowercase();
            let mut len = 0usize;
            for line in header.lines() {
                if let Some(v) = line.strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0);
                }
            }
            let already = head.len() - (pos + 4);
            let mut remaining = len.saturating_sub(already);
            while remaining > 0 {
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    break;
                }
                remaining = remaining.saturating_sub(n);
            }
            return len;
        }
        if head.len() > 16 * 1024 * 1024 {
            return head.len();
        }
    }
}

fn start_mock_server(chunks: Vec<Vec<u8>>, delay: Duration) -> MockServer {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let req_bytes = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let hits2 = Arc::clone(&hits);
    let req2 = Arc::clone(&req_bytes);
    let stop2 = Arc::clone(&stop);
    let handle = thread::spawn(move || {
        while !stop2.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    hits2.fetch_add(1, Ordering::Relaxed);
                    let n = read_request(&mut stream);
                    req2.fetch_add(n, Ordering::Relaxed);
                    let header = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
                    let _ = stream.write_all(header);
                    for chunk in &chunks {
                        if stop2.load(Ordering::Relaxed) {
                            break;
                        }
                        let _ = stream.write_all(chunk);
                        let _ = stream.flush();
                        if !delay.is_zero() {
                            thread::sleep(delay);
                        }
                    }
                    let _ = stream.flush();
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(1));
                }
                Err(_) => break,
            }
        }
    });
    MockServer { addr, hits, req_bytes, stop, handle: Some(handle) }
}

fn sse_delta(text: &str) -> Vec<u8> {
    let v = serde_json::json!({"choices":[{"index":0,"delta":{"content":text}}]});
    format!("data: {v}\n\n").into_bytes()
}

fn sse_usage() -> Vec<u8> {
    let v = serde_json::json!({
        "choices": [],
        "usage": {"prompt_tokens": 10, "completion_tokens": 20, "total_tokens": 30}
    });
    format!("data: {v}\n\n").into_bytes()
}

fn sse_done() -> Vec<u8> {
    b"data: [DONE]\n\n".to_vec()
}

// ---------------------------------------------------------------------------
// State / data helpers
// ---------------------------------------------------------------------------

fn probe_state(name: &str) -> (PathBuf, AppState) {
    let root = PathBuf::from(format!("/tmp/perf-b4-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let vault = root.join("vault");
    let app = root.join("app");
    fs::create_dir_all(&vault).unwrap();
    fs::create_dir_all(&app).unwrap();
    let s = AppState::setup(app, Some(vault));
    (root, s)
}

fn configure_ai(s: &mut AppState, addr: SocketAddr, vision: bool) {
    s.config.ai.base_url = format!("http://{addr}/v1");
    s.config.ai.api_key = "test-key".into();
    s.config.ai.model = "mock-chat".into();
    s.config.ai.max_tokens = 4096;
    s.config.ai.temperature = 0.0;
    s.config.ai.confirm_before_send = true;
    if vision {
        s.config.ai.vision.model = "mock-vision".into();
    }
}

fn open_note_text(s: &mut AppState, rel: &str, text: &str) {
    let root = s.vault.as_ref().unwrap().root.clone();
    fs::write(root.join(rel), text).unwrap();
    s.refresh_vault();
    s.open_note(rel);
}

/// 10,486 lines x 100 bytes = ~1 MiB.
fn big_note(lines: usize) -> String {
    let mut out = String::with_capacity(lines * 100);
    for i in 0..lines {
        let head = format!("L{i:05} ");
        out.push_str(&head);
        out.push_str(&"x".repeat(99 - head.len()));
        out.push('\n');
    }
    out
}

fn answer_lines(lines: usize) -> String {
    let mut out = String::with_capacity(lines * 48);
    for i in 0..lines {
        out.push_str(&format!("answer {i:05} 这是 AI 改写后的内容 abcdef\n"));
    }
    out
}

fn line_byte_offset(text: &str, line: usize) -> usize {
    text.split_inclusive('\n').take(line).map(|l| l.len()).sum()
}

fn wait_for_stream(s: &mut AppState, frame: Duration) {
    let mut tx = Tx::default();
    let t0 = Instant::now();
    let mut t = 0.0;
    while s.ai.streaming && t0.elapsed() < Duration::from_secs(30) {
        crate::app::poll(s, t, &mut tx);
        t += 16.0;
        if !frame.is_zero() {
            thread::sleep(frame);
        }
    }
}

// ---------------------------------------------------------------------------
// 1) Pre-send staging + pending summary
// ---------------------------------------------------------------------------

#[test]
fn perf_b4_stage_and_summary() {
    let (root, mut s) = probe_state("stage");
    let note = big_note(10_486);
    open_note_text(&mut s, "big.md", &note);
    s.set_mode(EditorMode::Edit);
    println!("PERF|note_bytes={}", note.len());

    let (ok, _) = measure("stage_rewrite_whole_1MB", || s.stage_ai_rewrite());
    assert!(ok);
    let (_, _) = measure("pending_summary_1MB_x10", || {
        for _ in 0..10 {
            let _ = s.pending_ai_summary();
        }
    });
    s.cancel_pending_ai();

    // 100 KiB selection -> summarize
    let start = line_byte_offset(&note, 1000);
    let end = line_byte_offset(&note, 2000);
    s.set_mode(EditorMode::Edit);
    s.editor.set_selection(start, end);
    let (ok, _) = measure("stage_summarize_selection_100KB", || s.stage_ai_summarize());
    assert!(ok);
    s.cancel_pending_ai();

    let (ok, _) = measure("stage_check_note_1MB", || s.stage_ai_check_note());
    assert!(ok);
    s.cancel_pending_ai();

    // Cancel is O(1): just drops the draft.
    assert!(s.stage_ai_rewrite());
    let (_, _) = measure("cancel_pending_1MB", || s.cancel_pending_ai());
    assert!(s.ai_pending.is_none());
    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------
// 2) confirm_pending_ai + streaming poll loop (mock SSE)
// ---------------------------------------------------------------------------

#[test]
fn perf_b4_stream_poll() {
    for (label, deltas, chunk, delay_ms) in [
        ("stream_10KB", 10usize, 1024usize, 1u64),
        ("stream_100KB", 100, 1024, 1),
        ("stream_1MB", 1000, 1024, 1),
        ("stream_4MB_fast", 4000, 1024, 0),
    ] {
        let mut chunks = Vec::with_capacity(deltas + 2);
        for i in 0..deltas {
            let text = format!("{i:04} {}", "y".repeat(chunk - 5));
            chunks.push(sse_delta(&text));
        }
        chunks.push(sse_usage());
        chunks.push(sse_done());
        let server = start_mock_server(chunks, Duration::from_millis(delay_ms));
        let (root, mut s) = probe_state(label);
        configure_ai(&mut s, server.addr, false);
        open_note_text(&mut s, "a.md", "# A\n\nshort note\n");
        s.set_mode(EditorMode::Edit);

        // Baseline poll cost with no streaming.
        let mut tx = Tx::default();
        let mut base = Duration::ZERO;
        for i in 0..20 {
            let t = i as f64 * 16.0;
            let t0 = Instant::now();
            let _ = crate::app::poll(&mut s, t, &mut tx);
            base += t0.elapsed();
        }
        println!("PERF|{label}_poll_baseline_avg|{:.3}ms", base.as_secs_f64() * 1000.0 / 20.0);

        assert!(s.stage_ai_rewrite());
        let (_, _) = measure(&format!("{label}_confirm_pending"), || s.confirm_pending_ai());
        assert!(s.ai.streaming);

        let t0 = Instant::now();
        let mut frames = 0usize;
        let mut poll_cpu = Duration::ZERO;
        let mut t = 1000.0;
        while s.ai.streaming && t0.elapsed() < Duration::from_secs(25) {
            let p0 = Instant::now();
            crate::app::poll(&mut s, t, &mut tx);
            poll_cpu += p0.elapsed();
            t += 16.0;
            frames += 1;
            thread::sleep(Duration::from_millis(16));
        }
        let wall = t0.elapsed();
        let content_len = s.ai.messages.last().map(|m| m.content.len()).unwrap_or(0);
        println!(
            "PERF|{label}_poll_total|wall={:.1}ms|poll_cpu={:.1}ms|frames={}|avg_poll={:.3}ms|final_content={}|writer_ms={:?}|hits={}",
            wall.as_secs_f64() * 1000.0,
            poll_cpu.as_secs_f64() * 1000.0,
            frames,
            poll_cpu.as_secs_f64() * 1000.0 / frames.max(1) as f64,
            content_len,
            s.ai.duration_ms,
            server.hits.load(Ordering::Relaxed),
        );
        let _ = fs::remove_dir_all(&root);
    }
}

// ---------------------------------------------------------------------------
// 3) flush_ai_chat: whole ai-chats.json rewrite per completed reply
// ---------------------------------------------------------------------------

#[test]
fn perf_b4_flush_chat_map() {
    let (root, mut s) = probe_state("flush");
    let msg = answer_lines(2000); // ~100 KiB
    for i in 0..40 {
        s.ai_chats
            .insert(format!("chat{i}"), vec![AiMessage::assistant(&msg)]);
    }
    s.ai_chat_key = Some("chat0".into());
    s.ai.messages = vec![AiMessage::assistant("new reply")];
    let (_, _) = measure("flush_ai_chat_40x100KB", || s.flush_ai_chat());
    let path = root.join("vault/.runenote/ai-chats.json");
    println!("PERF|ai_chats_json_bytes={}", fs::metadata(&path).map(|m| m.len()).unwrap_or(0));
    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------
// 4) Apply preview on a 1 MiB note: diff, card render, cancel, confirm
// ---------------------------------------------------------------------------

#[test]
fn perf_b4_apply_preview() {
    let (root, mut s) = probe_state("apply");
    let note = big_note(10_486);
    open_note_text(&mut s, "big.md", &note);
    let k = Kit::neutral(true);
    s.right_tab = RightTab::Ai;

    // --- append a 100 KiB answer ------------------------------------------
    s.ai.messages = vec![AiMessage::assistant(&answer_lines(1000))];
    let (ok, _) = measure("apply_preview_append_1MB", || s.preview_append_ai_message(0));
    assert!(ok);
    let diff_lines = s.apply_preview.as_ref().unwrap().preview.diff.len();
    println!("PERF|append_diff_lines={diff_lines}");
    s.ai.messages.clear(); // card-only render cost, without the AI bubble
    let _ = measure("render_apply_card_append", || {
        let el = right_panel::build(&s, &k);
        drop(el);
    });
    let _ = measure("diff_text_append", || {
        s.apply_preview.as_ref().unwrap().preview.diff_text()
    });
    let staged = s.apply_preview.take().unwrap();
    let _ = measure("drop_apply_preview_append", || drop(staged));
    assert_eq!(fs::read_to_string(s.vault.as_ref().unwrap().root.join("big.md")).unwrap(), note);

    // --- replace 800 lines with 800 lines (LCS under the 1e6 cell limit) ---
    let start = line_byte_offset(&note, 1000);
    let end = line_byte_offset(&note, 1800);
    s.ai.messages = vec![AiMessage::assistant(&answer_lines(800))];
    let (ok, _) = measure("apply_preview_replace_800x800_lcs", || {
        s.preview_replace_ai_message(0, start, end)
    });
    assert!(ok);
    s.ai.messages.clear();
    let _ = measure("render_apply_card_replace_lcs", || {
        let el = right_panel::build(&s, &k);
        drop(el);
    });
    s.cancel_apply_preview();
    assert!(s.apply_preview.is_none());

    // --- replace 990 lines with 990 lines (just under the 1e6 cell limit) -
    let start = line_byte_offset(&note, 1000);
    let end = line_byte_offset(&note, 1990);
    s.ai.messages = vec![AiMessage::assistant(&answer_lines(990))];
    let (ok, _) = measure("apply_preview_replace_990x990_near_limit", || {
        s.preview_replace_ai_message(0, start, end)
    });
    assert!(ok);
    s.cancel_apply_preview();

    // --- append a 1 MiB answer to a 1 MiB note ---------------------------
    s.ai.messages = vec![AiMessage::assistant(&answer_lines(10_000))];
    let (ok, _) = measure("apply_preview_append_1MB_answer", || s.preview_append_ai_message(0));
    assert!(ok);
    println!(
        "PERF|append_1MB_answer_diff_lines={}",
        s.apply_preview.as_ref().unwrap().preview.diff.len()
    );
    s.cancel_apply_preview();

    // --- replace 1200 lines with 1200 lines (over the 1e6 cell limit) -----
    let start = line_byte_offset(&note, 1000);
    let end = line_byte_offset(&note, 2200);
    s.ai.messages = vec![AiMessage::assistant(&answer_lines(1200))];
    let (ok, _) = measure("apply_preview_replace_1200x1200_overlimit", || {
        s.preview_replace_ai_message(0, start, end)
    });
    assert!(ok);
    s.ai.messages.clear();
    let _ = measure("render_apply_card_replace_overlimit", || {
        let el = right_panel::build(&s, &k);
        drop(el);
    });
    s.cancel_apply_preview();

    // --- whole-note rewrite: 10k x 10k lines, LCS skipped ----------------
    let big_answer = big_note(10_486);
    s.ai.messages = vec![AiMessage::assistant(&big_answer)];
    let (ok, _) = measure("apply_preview_replace_whole_10kx10k", || {
        s.preview_replace_ai_message(0, 0, note.len())
    });
    assert!(ok);
    let diff_lines = s.apply_preview.as_ref().unwrap().preview.diff.len();
    println!("PERF|whole_replace_diff_lines={diff_lines}");
    // The 1 MiB answer bubble alone (same panel, no apply card staged).
    s.apply_preview = None;
    let _ = measure("render_ai_message_1MB", || {
        let el = right_panel::build(&s, &k);
        drop(el);
    });
    // Rebuild the whole-note preview for the card-only measurement.
    assert!(s.preview_replace_ai_message(0, 0, note.len()));
    s.ai.messages.clear();
    let _ = measure("render_apply_card_whole_replace", || {
        let el = right_panel::build(&s, &k);
        drop(el);
    });

    // Confirm: 1 MiB stale check + clone + save.
    let proposed = s.apply_preview.as_ref().unwrap().preview.proposed().to_string();
    let (ok, _) = measure("confirm_apply_whole_1MB", || s.confirm_apply_preview());
    assert!(ok);
    assert_eq!(
        fs::read_to_string(s.vault.as_ref().unwrap().root.join("big.md")).unwrap(),
        proposed
    );

    // Stale preview on a 1 MiB note: the equality check fails, nothing written.
    s.ai.messages = vec![AiMessage::assistant("small answer")];
    assert!(s.preview_append_ai_message(0));
    s.tabs[0].draft.push_str("\n外部改动\n");
    let (ok, _) = measure("confirm_apply_stale_1MB", || s.confirm_apply_preview());
    assert!(!ok);
    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------
// 5) AI message / pending card render per frame
// ---------------------------------------------------------------------------

#[test]
fn perf_b4_render_panel() {
    let (root, mut s) = probe_state("render");
    let note = big_note(10_486);
    open_note_text(&mut s, "big.md", &note);
    let k = Kit::neutral(true);
    s.right_tab = RightTab::Ai;

    let _ = measure("render_panel_empty", || {
        let el = right_panel::build(&s, &k);
        drop(el);
    });

    s.ai.messages = (0..10).map(|i| AiMessage::assistant(&answer_lines(200 + i))).collect();
    let _ = measure("render_panel_10x10KB", || {
        let el = right_panel::build(&s, &k);
        drop(el);
    });

    s.ai.messages = vec![AiMessage::assistant(&answer_lines(2000))];
    let _ = measure("render_panel_1x100KB", || {
        let el = right_panel::build(&s, &k);
        drop(el);
    });

    s.ai.messages = vec![AiMessage::assistant(&big_note(10_486))];
    let _ = measure("render_panel_1x1MB", || {
        let el = right_panel::build(&s, &k);
        drop(el);
    });

    // Pending card: summary_lines flattens the whole prompt every frame.
    s.ai.messages.clear();
    s.set_mode(EditorMode::Edit);
    assert!(s.stage_ai_rewrite());
    let _ = measure("render_pending_card_1MB_prompt", || {
        let el = right_panel::build(&s, &k);
        drop(el);
    });
    s.cancel_pending_ai();
    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------
// 5b) Sending with a large conversation: history clone before trimming
// ---------------------------------------------------------------------------

#[test]
fn perf_b4_confirm_large_history() {
    let server = start_mock_server(vec![sse_delta("ok"), sse_usage(), sse_done()], Duration::ZERO);
    let (root, mut s) = probe_state("history");
    configure_ai(&mut s, server.addr, false);
    open_note_text(&mut s, "a.md", "# A\n\nbody\n");
    let msg = answer_lines(2000); // ~100 KiB per message
    for _ in 0..40 {
        s.ai.messages.push(AiMessage::assistant(&msg));
    }
    let (_, _) = measure("history_budget_4MB", || {
        crate::ai::history_budget(&s.ai.messages)
    });
    assert!(s.stage_ai_rewrite());
    let (_, _) = measure("confirm_pending_4MB_history", || s.confirm_pending_ai());
    wait_for_stream(&mut s, Duration::ZERO);
    assert_eq!(server.hits.load(Ordering::Relaxed), 1);
    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------
// 6) Vision: load_images / data URI / request body; zero network before confirm
// ---------------------------------------------------------------------------

fn write_fake_png(path: &std::path::Path, size: usize) {
    let mut bytes = Vec::with_capacity(size);
    bytes.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut x: u32 = 12345;
    while bytes.len() < size {
        x = x.wrapping_mul(1664525).wrapping_add(1013904223);
        bytes.extend_from_slice(&x.to_le_bytes());
    }
    bytes.truncate(size);
    fs::write(path, &bytes).unwrap();
}

#[test]
fn perf_b4_vision_load_and_body() {
    let (root, mut s) = probe_state("vision");
    let vault = s.vault.as_ref().unwrap().root.clone();
    fs::create_dir_all(vault.join("assets")).unwrap();
    write_fake_png(&vault.join("assets/a.png"), 4 * 1024 * 1024);
    write_fake_png(&vault.join("assets/b.png"), 4 * 1024 * 1024);
    reset_hwm();
    let rss0 = mem_kb("VmRSS:");

    let (imgs, _) = measure("vision_load_1x4MB", || {
        crate::ai_vision::load_images(&vault, &["assets/a.png"]).unwrap()
    });
    let hwm1 = mem_kb("VmHWM:");
    let (imgs2, _) = measure("vision_load_2x4MB", || {
        crate::ai_vision::load_images(&vault, &["assets/a.png", "assets/b.png"]).unwrap()
    });
    println!(
        "PERF|vision_rss|rss0={rss0}KB|hwm_after_1={hwm1}KB|hwm_after_2={}KB|rss_now={}KB",
        mem_kb("VmHWM:"),
        mem_kb("VmRSS:")
    );
    let raw = fs::read(vault.join("assets/a.png")).unwrap();
    let (b64, _) = measure("vision_base64_4MB", || crate::ai_vision::to_base64(&raw));
    println!("PERF|vision_base64_len={}", b64.len());

    let (parts, _) = measure("vision_content_parts_2x4MB", || {
        crate::ai_vision::content_parts("描述这张图", &imgs2)
    });
    let (value, _) = measure("vision_parts_to_json_value", || serde_json::to_value(&parts).unwrap());
    let (body, _) = measure("vision_request_body_to_string", || {
        serde_json::json!({
            "model": "mock-vision",
            "stream": true,
            "max_tokens": 512,
            "messages": [{"role": "user", "content": value}],
        })
        .to_string()
    });
    println!("PERF|vision_body_bytes={}", body.len());
    drop((imgs, imgs2, body, value, parts));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn perf_b4_vision_no_network_before_confirm() {
    let server = start_mock_server(
        vec![sse_delta("这是一张图片。"), sse_usage(), sse_done()],
        Duration::ZERO,
    );
    let (root, mut s) = probe_state("vision-net");
    configure_ai(&mut s, server.addr, true);
    let vault = s.vault.as_ref().unwrap().root.clone();
    fs::create_dir_all(vault.join("assets")).unwrap();
    write_fake_png(&vault.join("assets/a.png"), 1024 * 1024);
    open_note_text(&mut s, "a.md", "# A\n\n![[assets/a.png]]\n");

    // (a) staging reads nothing: delete the file after staging, then confirm fails.
    let (ok, _) = measure("vision_stage_pending", || s.ask_ai_view_image("assets/a.png"));
    assert!(ok);
    assert_eq!(server.hits.load(Ordering::Relaxed), 0, "stage must not hit the network");
    fs::remove_file(vault.join("assets/a.png")).unwrap();
    let (ok, _) = measure("vision_confirm_missing_file", || s.confirm_pending_ai());
    assert!(!ok, "confirm reads the image; a missing file must fail before the network");
    assert_eq!(server.hits.load(Ordering::Relaxed), 0);

    // (b) staging again with the file present: confirm loads the image synchronously,
    // then the network thread sends it.
    write_fake_png(&vault.join("assets/a.png"), 4 * 1024 * 1024);
    let (ok, _) = measure("vision_stage_pending_again", || s.ask_ai_view_image("assets/a.png"));
    assert!(ok);
    assert_eq!(server.hits.load(Ordering::Relaxed), 0);
    let (ok, _) = measure("vision_confirm_ui_thread_4MB", || s.confirm_pending_ai());
    assert!(ok);
    wait_for_stream(&mut s, Duration::from_millis(5));
    assert_eq!(server.hits.load(Ordering::Relaxed), 1);
    println!(
        "PERF|vision_request_bytes={}|messages={}",
        server.req_bytes.load(Ordering::Relaxed),
        s.ai.messages.len()
    );
    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------
// 7) Real gateway smoke: one short chat request through the app's own path
// ---------------------------------------------------------------------------

#[test]
fn perf_b4_gateway_smoke() {
    if std::env::var("PERF_B4_GATEWAY").as_deref() != Ok("1") {
        println!("PERF|gateway_app_chat|skipped (set PERF_B4_GATEWAY=1)");
        return;
    }
    let base = "http://127.0.0.1:3435/v1";
    let model = "bj-magpie/usa-magpie/generativelanguage-googleapis/gemini-2.5-flash-lite";
    let body = serde_json::json!({
        "model": model,
        "stream": true,
        "max_tokens": 32,
        "temperature": 0.0,
        "messages": [{"role": "user", "content": "只回复两个字：OK"}],
    });
    let task = Arc::new(Mutex::new(crate::ai::AiTask::default()));
    let t0 = Instant::now();
    let res = crate::ai::chat_stream_with_agent(&crate::ai::ai_agent(), base, "local", &body, &task);
    let ms = t0.elapsed().as_millis();
    let guard = task.lock().unwrap();
    println!(
        "PERF|gateway_app_chat|{ms}ms|ok={}|content={:?}|usage={:?}|error={:?}",
        res.is_ok(),
        guard.delta,
        guard.usage,
        guard.error
    );
}
