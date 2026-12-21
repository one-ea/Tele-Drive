//! Versioned remote-file manifests and recoverable part state.
//!
//! This module deliberately does not know about Telegram or any other remote
//! transport. It defines the durable application-level object that a transport
//! can publish and reconcile. Local validation chunks, remote storage parts,
//! and protocol upload segments remain separate layers.

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// The first remote manifest format supported by the prototype.
pub const REMOTE_PROTOCOL_VERSION: u32 = 1;

/// A local validation chunk referenced by one remote storage part.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalChunkRef {
    /// Zero-based local chunk ordinal.
    pub ordinal: u64,
    /// Absolute byte offset within the logical file.
    pub offset: u64,
    /// Chunk length in bytes.
    pub size: u64,
    /// SHA-256 of the local chunk, encoded as hexadecimal.
    pub sha256: String,
}

/// Durable state of one remote storage part.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemotePartState {
    /// The part has not been submitted.
    Pending,
    /// A send operation was started and its result is not yet known.
    Sending,
    /// The remote message was confirmed.
    Confirmed,
    /// The remote service reported a retryable failure.
    WaitingRetry,
    /// The result cannot currently be established safely.
    Unresolved,
}

impl RemotePartState {
    fn allows(self, next: Self) -> bool {
        self == next
            || matches!(
                (self, next),
                (Self::Pending, Self::Sending | Self::Unresolved)
                    | (
                        Self::Sending,
                        Self::Confirmed | Self::WaitingRetry | Self::Unresolved
                    )
                    | (Self::WaitingRetry, Self::Sending | Self::Unresolved)
                    | (
                        Self::Unresolved,
                        Self::Sending | Self::Confirmed | Self::WaitingRetry
                    )
            )
    }
}

/// One application-level object that can be sent as one remote file message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemotePart {
    /// Zero-based remote part ordinal.
    pub ordinal: u64,
    /// Absolute byte offset within the logical file.
    pub offset: u64,
    /// Part length in bytes.
    pub size: u64,
    /// SHA-256 of the part bytes, encoded as hexadecimal. It is absent while
    /// the part is only planned and becomes required before confirmation.
    pub sha256: Option<String>,
    /// Local chunks included in this part, in file order.
    pub local_chunks: Vec<LocalChunkRef>,
    /// Current durable submission state.
    pub state: RemotePartState,
    /// Stable remote message identifier after confirmation, represented as a
    /// string because Telegram identifiers can exceed JavaScript's safe integer
    /// range.
    pub message_id: Option<String>,
}

/// Versioned description of a logical file and its remote storage parts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteFileManifest {
    /// Protocol format version.
    pub protocol_version: u32,
    /// Idempotency key for this file version and publish attempt.
    pub operation_id: String,
    /// Logical file length in bytes.
    pub file_size: u64,
    /// SHA-256 of the complete logical file.
    pub file_sha256: String,
    /// Local validation chunk size used to create the references.
    pub local_chunk_size: u32,
    /// Target remote part size. A final part may be smaller, and a local chunk
    /// larger than this value is kept intact in its own part.
    pub remote_part_size: u64,
    /// Ordered remote parts.
    pub parts: Vec<RemotePart>,
}

impl RemoteFileManifest {
    /// Validate format, hashes, contiguous coverage, and durable part state.
    pub fn validate(&self) -> Result<()> {
        if self.protocol_version != REMOTE_PROTOCOL_VERSION {
            return Err(Error::Invalid(format!(
                "unsupported remote protocol version {}",
                self.protocol_version
            )));
        }
        validate_hash("operation_id", &self.operation_id)?;
        validate_hash("file_sha256", &self.file_sha256)?;
        if self.local_chunk_size == 0
            || self.local_chunk_size > crate::MAX_CHUNK_SIZE
            || self.remote_part_size == 0
        {
            return Err(Error::Invalid(
                "remote manifest chunk sizes must be positive".into(),
            ));
        }
        let mut file_offset = 0_u64;
        let mut expected_local_ordinal = 0_u64;
        for (expected_part, part) in self.parts.iter().enumerate() {
            if part.ordinal != expected_part as u64 {
                return Err(Error::Integrity(
                    "remote part ordinals are not contiguous".into(),
                ));
            }
            if let Some(sha256) = &part.sha256 {
                validate_hash("remote part sha256", sha256)?;
            }
            if part.state == RemotePartState::Confirmed
                && (part.sha256.is_none()
                    || part
                        .message_id
                        .as_deref()
                        .is_none_or(|id| !valid_message_id(id)))
            {
                return Err(Error::Integrity(
                    "confirmed remote parts need a part digest".into(),
                ));
            }
            if part.size == 0 || part.offset != file_offset {
                return Err(Error::Integrity(
                    "remote parts do not provide contiguous non-empty coverage".into(),
                ));
            }
            let mut part_offset = part.offset;
            let mut part_size = 0_u64;
            for chunk in &part.local_chunks {
                if chunk.ordinal != expected_local_ordinal
                    || chunk.offset != part_offset
                    || chunk.size == 0
                    || chunk.size > u64::from(self.local_chunk_size)
                    || chunk.size
                        != (self.file_size.saturating_sub(chunk.offset))
                            .min(u64::from(self.local_chunk_size))
                {
                    return Err(Error::Integrity(
                        "local chunk references are not contiguous".into(),
                    ));
                }
                validate_hash("local chunk sha256", &chunk.sha256)?;
                part_offset = part_offset
                    .checked_add(chunk.size)
                    .ok_or_else(|| Error::Invalid("remote manifest offset overflow".into()))?;
                part_size = part_size
                    .checked_add(chunk.size)
                    .ok_or_else(|| Error::Invalid("remote manifest size overflow".into()))?;
                expected_local_ordinal += 1;
            }
            if part_size != part.size {
                return Err(Error::Integrity(
                    "remote part size does not equal its local chunk references".into(),
                ));
            }
            file_offset = file_offset
                .checked_add(part.size)
                .ok_or_else(|| Error::Invalid("remote manifest size overflow".into()))?;
        }
        if file_offset != self.file_size {
            return Err(Error::Integrity(
                "remote parts do not cover the complete logical file".into(),
            ));
        }
        Ok(())
    }

    /// Return true only when every remote part has a confirmed message.
    pub fn is_fully_confirmed(&self) -> bool {
        self.validate().is_ok()
            && self
                .parts
                .iter()
                .all(|part| part.state == RemotePartState::Confirmed && part.message_id.is_some())
    }

    /// Change one part's state while preserving the recovery state machine.
    pub fn transition_part(
        &mut self,
        ordinal: u64,
        next: RemotePartState,
    ) -> Result<&mut RemotePart> {
        let part = self
            .parts
            .iter_mut()
            .find(|part| part.ordinal == ordinal)
            .ok_or_else(|| Error::NotFound(format!("remote part {ordinal}")))?;
        if !part.state.allows(next) {
            return Err(Error::Invalid(format!(
                "invalid remote part state transition {:?} -> {:?}",
                part.state, next
            )));
        }
        part.state = next;
        if next != RemotePartState::Confirmed {
            part.message_id = None;
        }
        Ok(part)
    }

    /// Record a confirmed remote message for an existing part.
    pub fn confirm_part(
        &mut self,
        ordinal: u64,
        message_id: impl Into<String>,
        sha256: impl Into<String>,
    ) -> Result<()> {
        let message_id = message_id.into();
        if !valid_message_id(&message_id) {
            return Err(Error::Invalid(
                "remote message id must be decimal text".into(),
            ));
        }
        let sha256 = sha256.into();
        validate_hash("remote part sha256", &sha256)?;
        if let Some(existing) = self
            .parts
            .iter()
            .find(|part| part.ordinal == ordinal && part.state == RemotePartState::Confirmed)
        {
            if existing.message_id.as_deref() == Some(message_id.as_str())
                && existing.sha256.as_deref() == Some(sha256.as_str())
            {
                return Ok(());
            }
            return Err(Error::Conflict(format!(
                "remote part {ordinal} was already confirmed with different data"
            )));
        }
        if let Some(expected) = self
            .parts
            .iter()
            .find(|part| part.ordinal == ordinal)
            .and_then(|part| part.sha256.as_ref())
            && expected != &sha256
        {
            return Err(Error::Integrity(
                "confirmed part digest differs from planned digest".into(),
            ));
        }
        let part = self.transition_part(ordinal, RemotePartState::Confirmed)?;
        part.message_id = Some(message_id);
        part.sha256 = Some(sha256);
        Ok(())
    }
}

/// Build a manifest by grouping complete local chunks into remote parts.
pub fn build_manifest(
    operation_id: impl Into<String>,
    file_size: u64,
    file_sha256: impl Into<String>,
    local_chunk_size: u32,
    remote_part_size: u64,
    local_chunks: &[LocalChunkRef],
) -> Result<RemoteFileManifest> {
    let operation_id = operation_id.into();
    let file_sha256 = file_sha256.into();
    validate_hash("operation_id", &operation_id)?;
    validate_hash("file_sha256", &file_sha256)?;
    if local_chunk_size == 0 || remote_part_size == 0 {
        return Err(Error::Invalid(
            "manifest chunk sizes must be positive".into(),
        ));
    }

    let mut parts = Vec::new();
    let mut current = Vec::new();
    let mut current_size = 0_u64;
    for chunk in local_chunks {
        if chunk.size == 0 {
            return Err(Error::Invalid("local chunks must be non-empty".into()));
        }
        validate_hash("local chunk sha256", &chunk.sha256)?;
        if !current.is_empty()
            && current_size
                .checked_add(chunk.size)
                .ok_or_else(|| Error::Invalid("remote manifest size overflow".into()))?
                > remote_part_size
        {
            parts.push(make_part(parts.len() as u64, &current, current_size)?);
            current.clear();
            current_size = 0;
        }
        current.push(chunk.clone());
        current_size = current_size
            .checked_add(chunk.size)
            .ok_or_else(|| Error::Invalid("remote manifest size overflow".into()))?;
    }
    if !current.is_empty() {
        parts.push(make_part(parts.len() as u64, &current, current_size)?);
    }
    let manifest = RemoteFileManifest {
        protocol_version: REMOTE_PROTOCOL_VERSION,
        operation_id,
        file_size,
        file_sha256,
        local_chunk_size,
        remote_part_size,
        parts,
    };
    manifest.validate()?;
    Ok(manifest)
}

fn make_part(ordinal: u64, chunks: &[LocalChunkRef], size: u64) -> Result<RemotePart> {
    let offset = chunks
        .first()
        .map(|chunk| chunk.offset)
        .ok_or_else(|| Error::Invalid("remote part cannot be empty".into()))?;
    // The remote part digest is intentionally left for the uploader, which has
    // access to bytes. The manifest still reserves the field and requires a
    // valid digest before publication or serialization as a committed object.
    Ok(RemotePart {
        ordinal,
        offset,
        size,
        sha256: None,
        local_chunks: chunks.to_vec(),
        state: RemotePartState::Pending,
        message_id: None,
    })
}

fn validate_hash(name: &str, value: &str) -> Result<()> {
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(Error::Invalid(format!(
            "{name} must be a 64-character hexadecimal digest"
        )));
    }
    Ok(())
}

fn valid_message_id(id: &str) -> bool {
    id.parse::<i64>()
        .ok()
        .is_some_and(|value| value > 0 && value.to_string() == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(ordinal: u64, offset: u64, size: u64, byte: char) -> LocalChunkRef {
        LocalChunkRef {
            ordinal,
            offset,
            size,
            sha256: byte.to_string().repeat(64),
        }
    }

    #[test]
    fn groups_local_chunks_into_ordered_remote_parts() -> Result<()> {
        let chunks = vec![
            chunk(0, 0, 4, 'a'),
            chunk(1, 4, 4, 'b'),
            chunk(2, 8, 4, 'c'),
            chunk(3, 12, 4, 'd'),
        ];
        let manifest = build_manifest("a".repeat(64), 16, "f".repeat(64), 4, 8, &chunks)?;
        assert_eq!(manifest.parts.len(), 2);
        assert_eq!(manifest.parts[0].size, 8);
        assert_eq!(manifest.parts[1].offset, 8);
        assert_eq!(manifest.parts[1].local_chunks[0].ordinal, 2);
        manifest.validate()?;
        assert!(!manifest.is_fully_confirmed());
        Ok(())
    }

    #[test]
    fn permits_a_local_chunk_larger_than_the_remote_target() -> Result<()> {
        let chunks = vec![chunk(0, 0, 12, 'a'), chunk(1, 12, 2, 'b')];
        let manifest = build_manifest("a".repeat(64), 14, "f".repeat(64), 12, 8, &chunks)?;
        assert_eq!(
            manifest
                .parts
                .iter()
                .map(|part| part.size)
                .collect::<Vec<_>>(),
            vec![12, 2]
        );
        Ok(())
    }

    #[test]
    fn confirmation_is_durable_and_duplicate_confirmation_is_idempotent() -> Result<()> {
        let chunks = vec![chunk(0, 0, 4, 'a')];
        let mut manifest = build_manifest("a".repeat(64), 4, "f".repeat(64), 4, 4, &chunks)?;
        assert!(manifest.confirm_part(0, "7", "b".repeat(64)).is_err());
        manifest.transition_part(0, RemotePartState::Sending)?;
        manifest.confirm_part(0, "7", "b".repeat(64))?;
        manifest.confirm_part(0, "7", "b".repeat(64))?;
        assert!(manifest.is_fully_confirmed());
        assert!(matches!(
            manifest.confirm_part(0, "8", "c".repeat(64)),
            Err(Error::Conflict(_))
        ));
        manifest.validate()?;
        Ok(())
    }

    #[test]
    fn rejects_missing_duplicate_or_out_of_order_local_coverage() {
        let invalid = vec![chunk(1, 0, 4, 'a')];
        assert!(build_manifest("a".repeat(64), 4, "f".repeat(64), 4, 4, &invalid,).is_err());

        let duplicate = vec![chunk(0, 0, 4, 'a'), chunk(0, 4, 4, 'b')];
        assert!(build_manifest("a".repeat(64), 8, "f".repeat(64), 4, 8, &duplicate,).is_err());
    }

    #[test]
    fn rejects_corrupt_manifest_coverage_and_invalid_transitions() -> Result<()> {
        let chunks = vec![chunk(0, 0, 4, 'a')];
        let mut manifest = build_manifest("a".repeat(64), 4, "f".repeat(64), 4, 4, &chunks)?;
        manifest.parts[0].size = 5;
        assert!(manifest.validate().is_err());

        let mut manifest = build_manifest("a".repeat(64), 4, "f".repeat(64), 4, 4, &chunks)?;
        manifest.transition_part(0, RemotePartState::Sending)?;
        assert!(
            manifest
                .transition_part(0, RemotePartState::Pending)
                .is_err()
        );
        Ok(())
    }
}
