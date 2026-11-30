use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::model::{MessageRole, SourceKind};

use super::catalog::AcceptedMetadata;
use super::jsonl::{read_bounded_lines, scan_json_records, string, timestamp_date};
use super::{
    DocumentKind, EmptyProjection, FullProjectionReason, MessageProjection, ProjectedSource,
    ProjectionCheckpoint, ProjectionMode, ProjectionOutcome, SessionProjection, SourceDocument,
    SourceError, SourceFile, build_session_summary, fallback_session_id, fallback_timestamp,
    first_user_title, time_range,
};

const FULL_TRANSCRIPT_FILE: &str = "transcript_full.jsonl";
const COMPACT_TRANSCRIPT_FILE: &str = "transcript.jsonl";
const USER_REQUEST_OPEN: &str = "<USER_REQUEST>";
const USER_REQUEST_CLOSE: &str = "</USER_REQUEST>";
const TRUNCATED_OPEN: &str = "<truncated ";
const TRUNCATED_CLOSE: &str = " bytes>";
const INJECTED_ENVELOPE_PREFIXES: &[&str] = &[
    "<ADDITIONAL_METADATA>",
    "<USER_SETTINGS_CHANGE>",
    "The following is a <SYSTEM_MESSAGE>",
    "<SYSTEM_MESSAGE>",
];

#[derive(Debug)]
struct AcceptedMessage {
    role: MessageRole,
    content_text: String,
    timestamp: String,
}

/// Antigravity and Antigravity CLI (`agy`) store each session under
/// `<root>/<conversation-id>/.system_generated/logs/` with `transcript_full.jsonl`
/// (untruncated records) and `transcript.jsonl` (middle-truncated compact copy),
/// alongside `logs/chunks/**` and `logs/media/**`. Discovery accepts both
/// top-level transcript files and `SourceCatalog::scan` shadows the compact twin
/// behind `transcript_full.jsonl`, indexing full dialogue text once per session
/// while falling back to `transcript.jsonl` when only the compact file exists.
pub(crate) fn is_transcript_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(OsStr::to_str) else {
        return false;
    };
    if name != FULL_TRANSCRIPT_FILE && name != COMPACT_TRANSCRIPT_FILE {
        return false;
    }
    let Some(logs_dir) = path.parent() else {
        return false;
    };
    if logs_dir.file_name() != Some(OsStr::new("logs")) {
        return false;
    }
    let Some(system_dir) = logs_dir.parent() else {
        return false;
    };
    if system_dir.file_name() != Some(OsStr::new(".system_generated")) {
        return false;
    }
    session_dir_id(path).is_some()
}

pub(crate) fn is_compact_transcript(path: &Path) -> bool {
    is_transcript_file(path) && path.file_name() == Some(OsStr::new(COMPACT_TRANSCRIPT_FILE))
}

/// The sibling transcript representation of the same Antigravity session:
/// `transcript_full.jsonl` <-> `transcript.jsonl`.
pub(crate) fn transcript_twin(path: &Path) -> Option<PathBuf> {
    if !is_transcript_file(path) {
        return None;
    }
    let twin = match path.file_name()?.to_str()? {
        FULL_TRANSCRIPT_FILE => COMPACT_TRANSCRIPT_FILE,
        COMPACT_TRANSCRIPT_FILE => FULL_TRANSCRIPT_FILE,
        _ => return None,
    };
    Some(path.with_file_name(twin))
}

pub(crate) fn inventory_metadata(path: &Path) -> Result<Option<AcceptedMetadata>, SourceError> {
    let mut path_date = None;
    let mut accepted_count = 0_usize;
    let mut hasher = Sha256::new();
    hasher.update(b"sherlog:antigravity:accepted:v2");

    scan_json_records(path, None, |record| {
        if let Some(model) = accepted_model(record) {
            hash_fields(&mut hasher, "model", &[&model]);
        }
        if let Some(message) = accepted_message(record) {
            accepted_count += 1;
            if path_date.is_none() {
                path_date = timestamp_date(&message.timestamp);
            }
            hash_fields(
                &mut hasher,
                role_text(message.role),
                &[&message.timestamp, &message.content_text],
            );
        }
        true
    })?;

    Ok((accepted_count > 0).then(|| AcceptedMetadata {
        cwd: String::new(),
        path_date,
        fingerprint: hex::encode(hasher.finalize()),
    }))
}

pub(crate) fn project(
    file: &SourceFile,
    read_limit: u64,
    checkpoint: Option<&ProjectionCheckpoint>,
) -> Result<ProjectionOutcome, SourceError> {
    if let Some(checkpoint) = checkpoint {
        return Ok(ProjectionOutcome::FullRequired {
            reason: if checkpoint.source_id == file.source_id {
                FullProjectionReason::DeltaUnsupported
            } else {
                FullProjectionReason::SourceMismatch
            },
            read_proof: None,
        });
    }

    let mut documents = Vec::new();
    let mut model = String::new();
    let read = read_bounded_lines(file, read_limit, 0, |record, raw_start, raw_end| {
        // Latest wins: the model can switch mid-session.
        if let Some(candidate) = accepted_model(record) {
            model = candidate;
        }
        let Some(message) = accepted_message(record) else {
            return Ok(());
        };
        let seq = documents.len() as i64;
        documents.push(SourceDocument {
            kind: DocumentKind::Message,
            message: MessageProjection {
                role: message.role,
                content_text: message.content_text,
                timestamp: message.timestamp,
                seq,
                source_kind: SourceKind::EventMsg,
            },
            raw_start,
            raw_end,
        });
        Ok(())
    })?;

    if read.proof.opened.identity != file.identity {
        return Ok(ProjectionOutcome::FullRequired {
            reason: FullProjectionReason::FileIdentityChanged,
            read_proof: Some(read.proof),
        });
    }
    let checkpoint = ProjectionCheckpoint {
        source_id: file.source_id,
        file_identity: read.proof.opened.identity.clone(),
        indexed_bytes: read.proof.safe_offset,
        prefix_digest: read.safe_prefix_digest,
        next_seq: documents.len() as i64,
        reducer_state: r#"{"version":2,"mode":"full_only"}"#.to_owned(),
    };
    if documents.is_empty() {
        return Ok(ProjectionOutcome::Skipped(EmptyProjection {
            read_proof: read.proof,
            checkpoint,
        }));
    }

    let native_session_id =
        session_dir_id(&file.file_path).unwrap_or_else(|| fallback_session_id(file));
    let session_key = format!("{}:{native_session_id}", file.source_id);
    let fallback = fallback_timestamp(file);
    let (started_at, ended_at) = time_range(&documents, [], &fallback);
    let session = SessionProjection {
        source_id: file.source_id,
        native_session_id,
        session_key: session_key.clone(),
        session_uuid: session_key,
        file_path: file.file_path.to_string_lossy().into_owned(),
        title: first_user_title(&documents).unwrap_or_else(|| "(no title)".to_owned()),
        summary_text: build_session_summary(&documents),
        compact_text: String::new(),
        reasoning_summary_text: String::new(),
        cwd: file.cwd.clone(),
        model,
        started_at,
        ended_at,
        document_count: documents.len() as u64,
    };
    Ok(ProjectionOutcome::Projected(Box::new(ProjectedSource {
        mode: ProjectionMode::Full,
        session,
        documents,
        read_proof: read.proof,
        checkpoint,
    })))
}

fn session_dir_id(path: &Path) -> Option<String> {
    path.parent()?
        .parent()?
        .parent()?
        .file_name()
        .and_then(OsStr::to_str)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

fn is_done_record(record: &Map<String, Value>) -> bool {
    record.get("status").and_then(Value::as_str) == Some("DONE")
}

fn is_content_truncated(record: &Map<String, Value>) -> bool {
    record
        .get("truncated_fields")
        .and_then(Value::as_array)
        .is_some_and(|fields| fields.iter().any(|field| field.as_str() == Some("content")))
}

fn accepted_model(record: &Map<String, Value>) -> Option<String> {
    if !is_done_record(record)
        || record.get("type").and_then(Value::as_str) != Some("PLANNER_RESPONSE")
        || record.get("source").and_then(Value::as_str) != Some("MODEL")
    {
        return None;
    }
    let model = string(record, "model");
    (!model.is_empty()).then_some(model)
}

fn accepted_message(record: &Map<String, Value>) -> Option<AcceptedMessage> {
    if !is_done_record(record) {
        return None;
    }
    let timestamp = string(record, "created_at");
    if timestamp.is_empty() {
        return None;
    }
    match (
        record.get("type").and_then(Value::as_str),
        record.get("source").and_then(Value::as_str),
    ) {
        (Some("USER_INPUT"), Some("USER_EXPLICIT")) => {
            let raw = string(record, "content");
            let content_text = extract_user_request(&raw, is_content_truncated(record));
            (!content_text.is_empty()).then_some(AcceptedMessage {
                role: MessageRole::User,
                content_text,
                timestamp,
            })
        }
        (Some("PLANNER_RESPONSE"), Some("MODEL")) => {
            let content_text = string(record, "content");
            (!content_text.is_empty()).then_some(AcceptedMessage {
                role: MessageRole::Assistant,
                content_text,
                timestamp,
            })
        }
        _ => None,
    }
}

/// Antigravity wraps explicit user prompts in `<USER_REQUEST>...</USER_REQUEST>`
/// (sometimes preceded by UI headers like `Comments on artifact URI: file:///...`)
/// and appends `<ADDITIONAL_METADATA>`, `<USER_SETTINGS_CHANGE>`, or hook
/// `<SYSTEM_MESSAGE>` blocks. Extract only the `<USER_REQUEST>` body when that
/// tag appears anywhere; in middle-truncated compact `transcript.jsonl` records
/// where `<truncated N bytes>` swallowed `</USER_REQUEST>`, keep only the user
/// prefix before the truncation marker. Unclosed non-truncated envelopes fail
/// closed so injected metadata and local file URIs never leak.
fn extract_user_request(raw: &str, content_truncated: bool) -> String {
    let trimmed = raw.trim();
    let Some(open_index) = trimmed.find(USER_REQUEST_OPEN) else {
        return strip_line_injected_envelopes(trimmed).trim().to_owned();
    };
    let after_open = &trimmed[open_index + USER_REQUEST_OPEN.len()..];
    if let Some(close_index) = find_outer_user_request_close(after_open) {
        return after_open[..close_index].trim().to_owned();
    }
    if content_truncated && let Some(trunc_index) = find_truncation_marker(after_open) {
        return strip_line_injected_envelopes(&after_open[..trunc_index])
            .trim()
            .to_owned();
    }
    String::new()
}

fn find_outer_user_request_close(after_open: &str) -> Option<usize> {
    for (index, _) in after_open.rmatch_indices(USER_REQUEST_CLOSE) {
        let tail = after_open[index + USER_REQUEST_CLOSE.len()..].trim_start();
        if tail.is_empty()
            || INJECTED_ENVELOPE_PREFIXES
                .iter()
                .any(|prefix| tail.starts_with(prefix))
        {
            return Some(index);
        }
    }
    None
}

fn find_truncation_marker(text: &str) -> Option<usize> {
    for (start, _) in text.match_indices(TRUNCATED_OPEN) {
        let rest = &text[start + TRUNCATED_OPEN.len()..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 && rest[digits..].starts_with(TRUNCATED_CLOSE) {
            return Some(start);
        }
    }
    None
}

fn strip_line_injected_envelopes(text: &str) -> &str {
    let mut cut = text.len();
    for prefix in INJECTED_ENVELOPE_PREFIXES {
        if text.starts_with(prefix) {
            return "";
        }
        for (index, _) in text.match_indices(prefix) {
            if text.as_bytes().get(index.wrapping_sub(1)) == Some(&b'\n') {
                cut = cut.min(index - 1);
            }
        }
    }
    &text[..cut]
}

fn role_text(role: MessageRole) -> &'static str {
    match role {
        MessageRole::User => "user",
        MessageRole::Assistant => "assistant",
    }
}

fn hash_fields(hasher: &mut Sha256, tag: &str, fields: &[&str]) {
    hash_value(hasher, tag);
    for field in fields {
        hash_value(hasher, field);
    }
}

fn hash_value(hasher: &mut Sha256, value: &str) {
    hasher.update((value.len() as u64).to_le_bytes());
    hasher.update(value.as_bytes());
}
