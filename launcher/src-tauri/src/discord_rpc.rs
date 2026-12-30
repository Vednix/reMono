//! Clean-room optional Discord Rich Presence over Windows Named Pipe IPC
//! (`\\.\pipe\discord-ipc-0`..`9`). Zero external crates, zero copyrighted game
//! names/logos/IDs hardcoded.
//!
//! Disabled by default; users opt in via Settings and supply their own free
//! Discord Application ID. Publishes only generic runtime telemetry:
//! e.g. `reMono v1.3.5 · Series X · 2560x1440` / `Running · RTX 5070 Ti`.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{SystemTime, UNIX_EPOCH};

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;

/// Encodes one Discord IPC packet: `[opcode: u32 LE][len: u32 LE][utf8 json]`.
pub fn encode_ipc_frame(opcode: u32, json_payload: &str) -> Vec<u8> {
    let body = json_payload.as_bytes();
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(&opcode.to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
    out
}

/// Builds a clean-room `SET_ACTIVITY` JSON payload with generic runtime info.
pub fn build_activity_payload(
    pid: u32,
    nonce: u64,
    details: &str,
    state: &str,
    start_unix_s: Option<u64>,
) -> String {
    let mut activity = serde_json::json!({
        "details": details,
        "state": state,
    });
    if let Some(ts) = start_unix_s {
        activity["timestamps"] = serde_json::json!({ "start": ts });
    }
    serde_json::json!({
        "cmd": "SET_ACTIVITY",
        "args": {
            "pid": pid,
            "activity": activity,
        },
        "nonce": nonce.to_string(),
    })
    .to_string()
}

/// Builds a `SET_ACTIVITY` clear payload (`activity: null`).
pub fn build_clear_payload(pid: u32, nonce: u64) -> String {
    serde_json::json!({
        "cmd": "SET_ACTIVITY",
        "args": { "pid": pid },
        "nonce": nonce.to_string(),
    })
    .to_string()
}

/// Validates a user-supplied Discord Application ID (17–21 ASCII digits).
pub fn valid_app_id(raw: &str) -> Option<&str> {
    let t = raw.trim();
    if (15..=22).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit()) {
        Some(t)
    } else {
        None
    }
}

#[derive(Default)]
struct RpcState {
    #[cfg(windows)]
    pipe: Option<std::fs::File>,
    app_id: String,
    start_ts: Option<u64>,
    nonce: u64,
}

#[derive(Clone, Default)]
pub struct DiscordRpc {
    inner: Arc<Mutex<RpcState>>,
    enabled: Arc<AtomicBool>,
}

impl DiscordRpc {
    pub fn update_status(&self, enabled: bool, raw_app_id: &str, details: &str, state: &str) {
        self.enabled.store(enabled, Ordering::Relaxed);
        let Some(app_id) = enabled.then(|| valid_app_id(raw_app_id)).flatten() else {
            self.clear();
            return;
        };
        #[cfg(windows)]
        {
            use std::io::Write;
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if g.app_id != app_id || g.pipe.is_none() {
                g.pipe = open_discord_pipe();
                g.app_id = app_id.to_owned();
                g.start_ts = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .ok()
                    .map(|d| d.as_secs());
                let hs = serde_json::json!({ "v": 1, "client_id": app_id }).to_string();
                let frame = encode_ipc_frame(OP_HANDSHAKE, &hs);
                let ok = g.pipe.as_mut().is_some_and(|p| p.write_all(&frame).is_ok());
                if !ok {
                    g.pipe = None;
                }
            }
            if g.pipe.is_some() {
                g.nonce = g.nonce.wrapping_add(1);
                let nonce = g.nonce;
                let start_ts = g.start_ts;
                let payload = build_activity_payload(
                    std::process::id(),
                    nonce,
                    details,
                    state,
                    start_ts,
                );
                let frame = encode_ipc_frame(OP_FRAME, &payload);
                let ok = g.pipe.as_mut().is_some_and(|p| p.write_all(&frame).is_ok());
                if !ok {
                    g.pipe = None;
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (app_id, details, state);
        }
    }

    pub fn clear(&self) {
        #[cfg(windows)]
        {
            use std::io::Write;
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if g.pipe.is_some() {
                g.nonce = g.nonce.wrapping_add(1);
                let nonce = g.nonce;
                let payload = build_clear_payload(std::process::id(), nonce);
                let frame = encode_ipc_frame(OP_FRAME, &payload);
                if let Some(pipe) = g.pipe.as_mut() {
                    let _ = pipe.write_all(&frame);
                }
            }
            g.pipe = None;
            g.start_ts = None;
        }
    }
}

#[cfg(windows)]
fn open_discord_pipe() -> Option<std::fs::File> {
    use std::fs::OpenOptions;
    for i in 0..10 {
        let path = format!(r"\\.\pipe\discord-ipc-{i}");
        if let Ok(file) = OpenOptions::new().read(true).write(true).open(&path) {
            return Some(file);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc_frame_header_encodes_opcode_and_length_le() {
        let body = r#"{"v":1}"#;
        let frame = encode_ipc_frame(OP_HANDSHAKE, body);
        assert_eq!(frame.len(), 8 + body.len());
        assert_eq!(u32::from_le_bytes(frame[0..4].try_into().unwrap()), OP_HANDSHAKE);
        assert_eq!(u32::from_le_bytes(frame[4..8].try_into().unwrap()), body.len() as u32);
        assert_eq!(&frame[8..], body.as_bytes());
    }

    #[test]
    fn app_id_validation_accepts_digits_only() {
        assert_eq!(valid_app_id(" 123456789012345678 "), Some("123456789012345678"));
        assert_eq!(valid_app_id(""), None);
        assert_eq!(valid_app_id("abc123456789012345"), None);
        assert_eq!(valid_app_id("12345"), None);
    }

    #[test]
    fn activity_payload_is_valid_clean_room_json() {
        let s = build_activity_payload(42, 7, "reMono v1.3.5 · Series X", "Running · GPU", Some(1700000000));
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["cmd"], "SET_ACTIVITY");
        assert_eq!(v["args"]["pid"], 42);
        assert_eq!(v["args"]["activity"]["timestamps"]["start"], 1700000000);
        assert!(!s.to_ascii_lowercase().contains("grand theft"));
    }
}
