//! Process-local byte counters only. Never retain arguments, code or response bodies.
use rmcp::model::{CallToolResult, Tool};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

static LISTS: AtomicU64 = AtomicU64::new(0);
static FULL: AtomicU64 = AtomicU64::new(0);
static SENT: AtomicU64 = AtomicU64::new(0);
static DISCOVERY: AtomicU64 = AtomicU64::new(0);
static FLOWS: AtomicU64 = AtomicU64::new(0);
static SOURCE: AtomicU64 = AtomicU64::new(0);
static INPUT: AtomicU64 = AtomicU64::new(0);
static OUTPUT: AtomicU64 = AtomicU64::new(0);

pub(super) fn listed(tools: &[(String, Tool)], projected: &[Tool]) {
    let direct: Vec<_> = tools.iter().map(|(_, t)| t).collect();
    LISTS.fetch_add(1, Relaxed);
    FULL.fetch_add(
        serde_json::to_vec(&direct).unwrap_or_default().len() as u64,
        Relaxed,
    );
    SENT.fetch_add(
        serde_json::to_vec(projected).unwrap_or_default().len() as u64,
        Relaxed,
    );
}

pub(super) fn discovery(result: &CallToolResult) {
    DISCOVERY.fetch_add(
        serde_json::to_vec(result).unwrap_or_default().len() as u64,
        Relaxed,
    );
}

pub(super) fn workflow(code: usize, intermediate: usize, result: usize) {
    FLOWS.fetch_add(1, Relaxed);
    SOURCE.fetch_add(code as u64, Relaxed);
    INPUT.fetch_add(intermediate as u64, Relaxed);
    OUTPUT.fetch_add(result as u64, Relaxed);
}

pub fn snapshot() -> Value {
    json!({"lists":LISTS.load(Relaxed),"full_bytes":FULL.load(Relaxed),
        "sent_bytes":SENT.load(Relaxed),"discovery_bytes":DISCOVERY.load(Relaxed),
        "workflows":FLOWS.load(Relaxed),"code_bytes":SOURCE.load(Relaxed),
        "intermediate_bytes":INPUT.load(Relaxed),"output_bytes":OUTPUT.load(Relaxed)})
}

// Bounded process-lifetime counters. No client names, arguments or bodies.
#[derive(Default, serde::Serialize)]
struct Activity {
    calls: u64,
    failures: u64,
    total_ms: u64,
    response_bytes: u64,
    last_used: u64,
}
type Key = (uuid::Uuid, String);
static ACTIVITY: std::sync::Mutex<std::collections::BTreeMap<Key, Activity>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

pub(super) fn record(
    space: uuid::Uuid,
    server: &str,
    failed: bool,
    elapsed: std::time::Duration,
    bytes: usize,
) {
    let mut all = ACTIVITY.lock().expect("activity");
    let key = (space, server.to_owned());
    if all.len() >= 4096 && !all.contains_key(&key) {
        if let Some(old) = all
            .iter()
            .min_by_key(|(_, a)| a.last_used)
            .map(|(k, _)| k.clone())
        {
            all.remove(&old);
        }
    }
    let a = all.entry(key).or_default();
    a.calls += 1;
    a.failures += u64::from(failed);
    a.total_ms += elapsed.as_millis() as u64;
    a.response_bytes += bytes as u64;
    a.last_used = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
}
pub fn activity(space: uuid::Uuid, server: &str) -> Value {
    let all = ACTIVITY.lock().expect("activity");
    json!(all.get(&(space, server.to_owned())))
}
