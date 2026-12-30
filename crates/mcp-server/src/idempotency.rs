//! P0.4 Durable Write Idempotency, Content Hashing, Scope Locking, and
//! Lost-Response Reconciliation Journal for `MCP_AutoCAD`.
//!
//! Design invariants:
//! - Decouples per-transmission wire `request_id` from stable write `idempotency_key`.
//! - Binds each `idempotency_key` to `(drawing_id, input_drawing_token, operations_hash, content_hash)`.
//! - Persists records atomically to disk when configured (`AUTOCAD_MCP_JOURNAL_DIR` or explicit path)
//!   so server restarts preserve committed receipts and uncertain scope locks.
//! - Rejects same `idempotency_key` with different payload, different drawing, or mismatched base token.
//! - Locks further writes on a drawing whenever a write outcome is `UncertainPendingReconciliation`,
//!   while keeping read tools fully available for reconciliation.
//! - Tracks `committed_in_cad_session` separately from `persisted_to_disk` (journal alone NEVER proves disk save).

use chrono::{DateTime, Utc};
use project_schema::{CadOperation, ErrorCode, ExecuteBatchResult, StructuredError};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use uuid::Uuid;

/// Lifecycle state of an idempotent write operation tracked by the MCP server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OperationState {
    InFlight,
    CommittedInSession,
    UncertainPendingReconciliation,
    FailedPreCommit,
    RolledBack,
}

/// Persistent write-journal record bound to an `idempotency_key`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct IdempotentOperationRecord {
    pub idempotency_key: String,
    pub execution_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_id: Option<String>,
    pub drawing_id: String,
    pub input_drawing_token: String,
    pub operations_hash: String,
    pub content_hash: String,
    pub state: OperationState,
    pub committed_in_cad_session: bool,
    pub persisted_to_disk: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persisted_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_result: Option<ExecuteBatchResult>,
}

/// Public summary of a reconciliation attempt for a previously uncertain write.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ReconciliationStatus {
    pub idempotency_key: String,
    pub execution_id: String,
    pub drawing_id: String,
    pub state: OperationState,
    pub committed_in_cad_session: bool,
    pub persisted_to_disk: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persisted_path: Option<String>,
    pub scope_locked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch_result: Option<ExecuteBatchResult>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct PersistedJournalFile {
    schema_version: u32,
    records: BTreeMap<String, IdempotentOperationRecord>,
}

/// Pure-Rust FIPS 180-4 SHA-256 returning lowercase 64-char hex digest (zero external dependencies).
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = String::with_capacity(64);
    for word in h {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{word:08x}");
    }
    out
}

/// Canonicalize a JSON value recursively with sorted object keys for deterministic hashing.
fn canonicalize_value(val: &serde_json::Value) -> serde_json::Value {
    match val {
        serde_json::Value::Object(map) => {
            let mut sorted: BTreeMap<String, serde_json::Value> = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k.clone(), canonicalize_value(v));
            }
            let mut out = serde_json::Map::new();
            for (k, v) in sorted {
                out.insert(k, v);
            }
            serde_json::Value::Object(out)
        }
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.iter().map(canonicalize_value).collect())
        }
        other => other.clone(),
    }
}

pub fn canonical_json_string(val: &serde_json::Value) -> String {
    let norm = canonicalize_value(val);
    serde_json::to_string(&norm).unwrap_or_default()
}

pub fn compute_operations_hash(operations: &[CadOperation]) -> String {
    let val = serde_json::to_value(operations).unwrap_or(serde_json::Value::Null);
    sha256_hex(canonical_json_string(&val).as_bytes())
}

pub fn compute_content_hash(
    drawing_id: &str,
    input_drawing_token: &str,
    operations_hash: &str,
) -> String {
    let envelope = serde_json::json!({
        "drawing_id": drawing_id,
        "input_drawing_token": input_drawing_token,
        "operations_hash": operations_hash,
    });
    sha256_hex(canonical_json_string(&envelope).as_bytes())
}

/// Extract stable `drawing_id` from tokens of form `<session>:<drawing_id>:<revision>`.
pub fn extract_drawing_id_from_token(token: &str) -> Option<String> {
    let mut parts = token.split(':');
    let _sess = parts.next()?;
    let dwg_id = parts.next()?;
    let _rev = parts.next()?;
    if dwg_id.trim().is_empty() {
        None
    } else {
        Some(dwg_id.trim().to_string())
    }
}

/// Validate explicit `idempotency_key` syntax (non-empty, bounded length, no control chars).
pub fn normalize_idempotency_key(raw: &str) -> Result<String, StructuredError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 160 {
        return Err(StructuredError::new(
            ErrorCode::InvalidParameters,
            "idempotency_key must be between 1 and 160 visible characters.",
        ));
    }
    if trimmed.chars().any(|c| c.is_control() || c == '|') {
        return Err(StructuredError::new(
            ErrorCode::InvalidParameters,
            "idempotency_key must not contain control characters or '|'.",
        ));
    }
    Ok(trimmed.to_string())
}

/// Thread-safe, optionally disk-persisted operation journal + per-drawing write serializer.
pub struct DurableOperationJournal {
    journal_path: Option<PathBuf>,
    records: RwLock<HashMap<String, IdempotentOperationRecord>>,
    drawing_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    disk_io_lock: Mutex<()>,
}

impl DurableOperationJournal {
    /// Create an in-memory-only journal (ideal for isolated mock tests).
    pub fn in_memory() -> Self {
        Self {
            journal_path: None,
            records: RwLock::new(HashMap::new()),
            drawing_locks: Mutex::new(HashMap::new()),
            disk_io_lock: Mutex::new(()),
        }
    }

    /// Create or reload a disk-persisted journal stored under `dir/write_journal.json`.
    /// Any records left `InFlight` by a previous crashed server process are automatically
    /// promoted to `UncertainPendingReconciliation` so writes remain scope-locked until reconciled.
    pub fn from_dir(dir: &Path) -> Result<Self, StructuredError> {
        fs::create_dir_all(dir).map_err(|e| {
            StructuredError::new(
                ErrorCode::InternalError,
                format!("Failed creating write journal directory '{}': {e}", dir.display()),
            )
        })?;
        let journal_path = dir.join("write_journal.json");
        let mut loaded: HashMap<String, IdempotentOperationRecord> = HashMap::new();
        let mut dirty = false;

        if journal_path.exists() {
            let raw = fs::read_to_string(&journal_path).map_err(|e| {
                StructuredError::new(
                    ErrorCode::InternalError,
                    format!("Failed reading write journal '{}': {e}", journal_path.display()),
                )
            })?;
            if !raw.trim().is_empty() {
                let parsed: PersistedJournalFile = serde_json::from_str(&raw).map_err(|e| {
                    StructuredError::new(
                        ErrorCode::InternalError,
                        format!("Corrupt write journal '{}': {e}", journal_path.display()),
                    )
                })?;
                for (k, mut rec) in parsed.records {
                    if rec.state == OperationState::InFlight {
                        rec.state = OperationState::UncertainPendingReconciliation;
                        rec.last_error = Some(
                            "Previous MCP server process exited while write was in-flight; reconciliation required."
                                .to_string(),
                        );
                        rec.updated_at = Utc::now();
                        dirty = true;
                    }
                    loaded.insert(k, rec);
                }
            }
        }

        let journal = Self {
            journal_path: Some(journal_path),
            records: RwLock::new(loaded),
            drawing_locks: Mutex::new(HashMap::new()),
            disk_io_lock: Mutex::new(()),
        };
        if dirty {
            journal.flush_to_disk()?;
        }
        Ok(journal)
    }

    /// Resolve default journal based on environment variable `AUTOCAD_MCP_JOURNAL_DIR`
    /// or per-user local app data (uses in-memory mode for simulated bridges unless env var is explicitly set).
    pub fn from_env(is_simulated: bool) -> Self {
        if let Ok(custom) = std::env::var("AUTOCAD_MCP_JOURNAL_DIR") {
            let trimmed = custom.trim();
            if !trimmed.is_empty() {
                if let Ok(j) = Self::from_dir(Path::new(trimmed)) {
                    return j;
                }
            }
        }
        if is_simulated {
            return Self::in_memory();
        }
        let default_dir = std::env::var("LOCALAPPDATA")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(|la| PathBuf::from(la).join("KTS-Data").join("AutoCAD-MCP").join("journal"))
            .unwrap_or_else(|| std::env::temp_dir().join("kts-autocad-mcp-journal"));
        Self::from_dir(&default_dir).unwrap_or_else(|_| Self::in_memory())
    }

    pub fn journal_path(&self) -> Option<&Path> {
        self.journal_path.as_deref()
    }

    /// Acquire an async per-drawing serialization mutex so concurrent write clients on the
    /// same drawing cannot race each other.
    pub fn drawing_write_mutex(&self, drawing_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let key = drawing_id.to_lowercase();
        let mut map = self.drawing_locks.lock().unwrap_or_else(|e| e.into_inner());
        map.entry(key)
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    pub fn get(&self, idempotency_key: &str) -> Option<IdempotentOperationRecord> {
        self.records
            .read()
            .ok()
            .and_then(|g| g.get(idempotency_key).cloned())
    }

    pub fn find_by_execution_id(&self, execution_id: &str) -> Option<IdempotentOperationRecord> {
        self.records.read().ok().and_then(|g| {
            g.values()
                .find(|r| r.execution_id == execution_id)
                .cloned()
        })
    }

    /// Returns any record locking writes on `drawing_id` (`InFlight` or `UncertainPendingReconciliation`).
    pub fn find_blocking_uncertain_for_drawing(
        &self,
        drawing_id: &str,
        except_key: Option<&str>,
    ) -> Option<IdempotentOperationRecord> {
        let guard = self.records.read().ok()?;
        guard
            .values()
            .find(|r| {
                r.drawing_id.eq_ignore_ascii_case(drawing_id)
                    && matches!(
                        r.state,
                        OperationState::UncertainPendingReconciliation | OperationState::InFlight
                    )
                    && except_key.map_or(true, |ek| r.idempotency_key != ek)
            })
            .cloned()
    }

    pub fn upsert(&self, record: IdempotentOperationRecord) -> Result<(), StructuredError> {
        {
            let mut guard = self.records.write().map_err(|_| {
                StructuredError::new(ErrorCode::InternalError, "OperationJournal lock poisoned")
            })?;
            guard.insert(record.idempotency_key.clone(), record);
        }
        self.flush_to_disk()
    }

    pub fn mark_rolled_back(&self, execution_id: &str) -> Result<(), StructuredError> {
        let mut changed = false;
        {
            let mut guard = self.records.write().map_err(|_| {
                StructuredError::new(ErrorCode::InternalError, "OperationJournal lock poisoned")
            })?;
            for rec in guard.values_mut() {
                if rec.execution_id == execution_id {
                    rec.state = OperationState::RolledBack;
                    rec.committed_in_cad_session = false;
                    rec.updated_at = Utc::now();
                    changed = true;
                }
            }
        }
        if changed {
            self.flush_to_disk()?;
        }
        Ok(())
    }

    /// Mark committed operations on `drawing_id` as persisted to disk ONLY after a verified `save_drawing`.
    pub fn mark_drawing_persisted(
        &self,
        drawing_id: &str,
        saved_path: &str,
    ) -> Result<usize, StructuredError> {
        let mut count = 0usize;
        {
            let mut guard = self.records.write().map_err(|_| {
                StructuredError::new(ErrorCode::InternalError, "OperationJournal lock poisoned")
            })?;
            for rec in guard.values_mut() {
                if rec.drawing_id.eq_ignore_ascii_case(drawing_id)
                    && rec.state == OperationState::CommittedInSession
                    && rec.committed_in_cad_session
                {
                    rec.persisted_to_disk = true;
                    rec.persisted_path = Some(saved_path.to_string());
                    if let Some(br) = &mut rec.batch_result {
                        br.persisted_to_disk = true;
                    }
                    rec.updated_at = Utc::now();
                    count += 1;
                }
            }
        }
        if count > 0 {
            self.flush_to_disk()?;
        }
        Ok(count)
    }

    /// Validate that an incoming retry with an existing `idempotency_key` matches the bound
    /// drawing, operations content hash, and (if explicitly supplied) base drawing_token.
    pub fn validate_same_key_binding(
        existing: &IdempotentOperationRecord,
        active_drawing_id: &str,
        incoming_ops_hash: &str,
        explicit_input_token: Option<&str>,
    ) -> Result<(), StructuredError> {
        if !existing.drawing_id.eq_ignore_ascii_case(active_drawing_id) {
            return Err(StructuredError::new(
                ErrorCode::IdempotencyConflict,
                format!(
                    "Idempotency key '{}' is bound to drawing '{}', but active drawing is '{}'. Refusing to write to a different drawing.",
                    existing.idempotency_key, existing.drawing_id, active_drawing_id
                ),
            )
            .with_details(serde_json::json!({
                "idempotency_key": existing.idempotency_key,
                "bound_drawing_id": existing.drawing_id,
                "active_drawing_id": active_drawing_id,
            })));
        }

        if existing.operations_hash != incoming_ops_hash {
            return Err(StructuredError::new(
                ErrorCode::IdempotencyConflict,
                format!(
                    "Idempotency key '{}' was already used with different operation content (expected ops_hash={}, got={}). Generate a new idempotency_key for distinct mutations.",
                    existing.idempotency_key,
                    &existing.operations_hash[..12],
                    &incoming_ops_hash[..12],
                ),
            )
            .with_details(serde_json::json!({
                "idempotency_key": existing.idempotency_key,
                "expected_operations_hash": existing.operations_hash,
                "incoming_operations_hash": incoming_ops_hash,
                "existing_state": existing.state,
            })));
        }

        if let Some(tok) = explicit_input_token {
            let matches_before = tok == existing.input_drawing_token;
            let matches_after = existing
                .batch_result
                .as_ref()
                .is_some_and(|br| br.drawing_token_after == tok);
            if !matches_before && !matches_after {
                return Err(StructuredError::new(
                    ErrorCode::IdempotencyConflict,
                    format!(
                        "Idempotency key '{}' is bound to input drawing_token '{}', not '{}'.",
                        existing.idempotency_key, existing.input_drawing_token, tok
                    ),
                )
                .with_details(serde_json::json!({
                    "idempotency_key": existing.idempotency_key,
                    "bound_input_token": existing.input_drawing_token,
                    "provided_token": tok,
                })));
            }
        }
        Ok(())
    }

    fn flush_to_disk(&self) -> Result<(), StructuredError> {
        let Some(path) = &self.journal_path else {
            return Ok(());
        };
        let _io_guard = self.disk_io_lock.lock().unwrap_or_else(|e| e.into_inner());
        let snapshot: BTreeMap<String, IdempotentOperationRecord> = {
            let guard = self.records.read().map_err(|_| {
                StructuredError::new(ErrorCode::InternalError, "OperationJournal lock poisoned")
            })?;
            guard.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
        };
        let payload = PersistedJournalFile {
            schema_version: 1,
            records: snapshot,
        };
        let bytes = serde_json::to_vec_pretty(&payload).map_err(|e| {
            StructuredError::new(
                ErrorCode::InternalError,
                format!("Failed serializing write journal: {e}"),
            )
        })?;

        let tmp_name = format!("write_journal.{}.tmp", Uuid::new_v4().simple());
        let tmp_path = path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(tmp_name);
        {
            let mut file = File::create(&tmp_path).map_err(|e| {
                StructuredError::new(
                    ErrorCode::InternalError,
                    format!("Failed creating temp journal '{}': {e}", tmp_path.display()),
                )
            })?;
            file.write_all(&bytes).map_err(|e| {
                StructuredError::new(
                    ErrorCode::InternalError,
                    format!("Failed writing temp journal '{}': {e}", tmp_path.display()),
                )
            })?;
            file.sync_all().map_err(|e| {
                StructuredError::new(
                    ErrorCode::InternalError,
                    format!("Failed syncing temp journal '{}': {e}", tmp_path.display()),
                )
            })?;
        }
        // Atomic replace on Unix; on Windows remove existing target first if rename fails with AlreadyExists
        if let Err(first_err) = fs::rename(&tmp_path, path) {
            if path.exists() {
                let _ = fs::remove_file(path);
                fs::rename(&tmp_path, path).map_err(|e| {
                    let _ = fs::remove_file(&tmp_path);
                    StructuredError::new(
                        ErrorCode::InternalError,
                        format!(
                            "Failed committing write journal '{}' (first={first_err}): {e}",
                            path.display()
                        ),
                    )
                })?;
            } else {
                let _ = fs::remove_file(&tmp_path);
                return Err(StructuredError::new(
                    ErrorCode::InternalError,
                    format!(
                        "Failed committing write journal '{}': {first_err}",
                        path.display()
                    ),
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn canonical_json_is_key_order_invariant() {
        let a = serde_json::json!({"b": 2, "a": {"z": 1, "y": 3}});
        let b = serde_json::json!({"a": {"y": 3, "z": 1}, "b": 2});
        assert_eq!(canonical_json_string(&a), canonical_json_string(&b));
    }

    #[test]
    fn extract_drawing_id_parses_standard_tokens() {
        assert_eq!(
            extract_drawing_id_from_token("sess123:dwg-1:42").as_deref(),
            Some("dwg-1")
        );
        assert_eq!(extract_drawing_id_from_token("invalid"), None);
    }
}
