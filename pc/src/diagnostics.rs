use serde::Serialize;
use std::collections::VecDeque;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_LOG_ENTRIES: usize = 500;
const MAX_LOG_FILE_BYTES: u64 = 512 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticEntry {
    pub ts_epoch_ms: u64,
    pub level: String,
    pub source: String,
    pub message: String,
}

/// Sanitize accidental credentials (64/32-char hex tokens, `k=...` QR keys, 6-digit pairing
/// codes, and `X-DualPad-Token` headers) before recording or exporting diagnostics.
pub fn sanitize_message(raw: &str) -> String {
    let mut out = raw.to_string();

    // Redact `k=<base64url>` query parameters
    let mut search_from = 0;
    while let Some(rel) = out[search_from..].find("k=") {
        let pos = search_from + rel;
        let start = pos + 2;
        let end = out[start..]
            .find(|c: char| c == '&' || c.is_whitespace() || c == '"' || c == '\'')
            .map(|r| start + r)
            .unwrap_or(out.len());
        if end > start + 8 && &out[start..end] != "[REDACTED_KEY]" {
            out.replace_range(start..end, "[REDACTED_KEY]");
            search_from = start + "[REDACTED_KEY]".len();
        } else {
            search_from = end.max(start);
        }
    }

    // Redact 64-char or 32-char lowercase/uppercase hex secrets separated by any non-alphanumeric char
    let mut tokens: Vec<String> = Vec::new();
    for part in out.split(|c: char| !c.is_ascii_alphanumeric()) {
        if (part.len() == 64 || part.len() == 32) && part.bytes().all(|b| b.is_ascii_hexdigit()) {
            tokens.push(part.to_string());
        }
    }
    for tok in tokens {
        out = out.replace(&tok, "[REDACTED_SECRET]");
    }

    // Redact explicit pairing-code contexts ("code: 123456" / "code=123456")
    for marker in ["code=", "code: ", "code:"] {
        let mut from = 0;
        loop {
            let lower = out.to_ascii_lowercase();
            let Some(rel) = lower[from..].find(marker) else {
                break;
            };
            let start = from + rel + marker.len();
            if out.len() >= start + 6
                && out.as_bytes()[start..start + 6]
                    .iter()
                    .all(|b| b.is_ascii_digit())
            {
                let mut end = start + 6;
                while end < out.len() && out.as_bytes()[end].is_ascii_digit() {
                    end += 1;
                }
                if end == start + 6 {
                    out.replace_range(start..end, "[REDACTED_CODE]");
                    from = start + "[REDACTED_CODE]".len();
                    continue;
                }
            }
            from = start;
        }
    }

    out
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Clone)]
pub struct DiagnosticsLog {
    entries: Arc<Mutex<VecDeque<DiagnosticEntry>>>,
    log_path: Arc<Option<PathBuf>>,
}

impl DiagnosticsLog {
    pub fn new(config_dir: Option<&Path>) -> Self {
        let log_path = config_dir.map(|d| d.join("dualpad.log"));
        Self {
            entries: Arc::new(Mutex::new(VecDeque::with_capacity(MAX_LOG_ENTRIES))),
            log_path: Arc::new(log_path),
        }
    }

    pub fn in_memory() -> Self {
        Self::new(None)
    }

    pub fn record(&self, level: &str, source: &str, message: &str) {
        let clean = sanitize_message(message);
        let entry = DiagnosticEntry {
            ts_epoch_ms: now_ms(),
            level: level.to_string(),
            source: source.to_string(),
            message: clean,
        };
        {
            let mut g = self.entries.lock().unwrap();
            if g.len() >= MAX_LOG_ENTRIES {
                g.pop_front();
            }
            g.push_back(entry.clone());
        }
        if let Some(path) = self.log_path.as_ref() {
            let _ = append_log_line(path, &entry);
        }
    }

    pub fn info(&self, source: &str, message: &str) {
        self.record("info", source, message);
    }

    pub fn warn(&self, source: &str, message: &str) {
        self.record("warn", source, message);
    }

    pub fn error(&self, source: &str, message: &str) {
        self.record("error", source, message);
    }

    pub fn recent(&self, limit: usize) -> Vec<DiagnosticEntry> {
        let g = self.entries.lock().unwrap();
        let n = limit.clamp(1, MAX_LOG_ENTRIES);
        let start = g.len().saturating_sub(n);
        g.iter().skip(start).cloned().collect()
    }

    pub fn len(&self) -> usize {
        self.entries.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn clear(&self) {
        self.entries.lock().unwrap().clear();
    }
}

fn append_log_line(path: &Path, entry: &DiagnosticEntry) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(meta) = std::fs::metadata(path) {
        if meta.len() > MAX_LOG_FILE_BYTES {
            let rotated = path.with_extension("log.1");
            let _ = std::fs::rename(path, rotated);
        }
    }
    let mut f = OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(
        f,
        "[{}] [{}] [{}] {}",
        entry.ts_epoch_ms, entry.level, entry.source, entry.message
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_tokens_qr_keys_and_pairing_codes() {
        let hex64 = "a".repeat(64);
        let msg = format!("token {hex64} uri=dualpad://1.2.3.4:3460?v=2&id=1&k=AbCdEfGhIjKlMnOpQrStUvWx&slot=1 code: 482913");
        let clean = sanitize_message(&msg);
        assert!(!clean.contains(&hex64));
        assert!(!clean.contains("AbCdEfGhIjKlMnOpQrStUvWx"));
        assert!(!clean.contains("482913"));
        assert!(clean.contains("[REDACTED_SECRET]"));
        assert!(clean.contains("[REDACTED_KEY]"));
        assert!(clean.contains("[REDACTED_CODE]"));
    }

    #[test]
    fn ring_buffer_is_bounded() {
        let log = DiagnosticsLog::in_memory();
        for i in 0..(MAX_LOG_ENTRIES + 50) {
            log.info("test", &format!("event {i}"));
        }
        let all = log.recent(MAX_LOG_ENTRIES);
        assert_eq!(all.len(), MAX_LOG_ENTRIES);
        assert!(all
            .last()
            .unwrap()
            .message
            .contains(&format!("{}", MAX_LOG_ENTRIES + 49)));
    }
}
