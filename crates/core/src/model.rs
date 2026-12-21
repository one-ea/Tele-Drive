use serde::Serialize;

/// A persisted transfer and its current progress.
#[derive(Debug, Clone, Serialize)]
pub struct Task {
    /// Repository-local task identifier.
    pub id: i64,
    /// Canonical virtual file path.
    pub path: String,
    /// Source byte length observed when queued.
    pub size: u64,
    /// Expected SHA-256 of the whole file.
    pub sha256: String,
    /// Application-level chunk size in bytes.
    pub chunk_size: u32,
    /// Persisted task state.
    pub state: TaskState,
    /// Number of chunks durably recorded by the local backend.
    pub completed_chunks: u64,
    /// Most recent failure description, if any.
    pub last_error: Option<String>,
}

/// States supported by the local transfer prototype.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    /// Ready to process.
    Queued,
    /// Processing, or interrupted during processing.
    Uploading,
    /// Explicitly paused at a durable chunk boundary.
    Paused,
    /// A retryable attempt failed.
    Failed,
    /// The file and its complete manifest are published locally.
    Completed,
    /// Cancelled without publishing a file.
    Cancelled,
}

impl TaskState {
    pub(crate) fn parse(value: &str) -> crate::Result<Self> {
        match value {
            "queued" => Ok(Self::Queued),
            "uploading" => Ok(Self::Uploading),
            "paused" => Ok(Self::Paused),
            "failed" => Ok(Self::Failed),
            "completed" => Ok(Self::Completed),
            "cancelled" => Ok(Self::Cancelled),
            _ => Err(crate::Error::Integrity("unknown task state".into())),
        }
    }
}

/// A complete file visible in the local catalogue.
#[derive(Debug, Clone, Serialize)]
pub struct FileEntry {
    /// Stable local identifier, retained through renames.
    pub id: i64,
    /// Canonical virtual path.
    pub path: String,
    /// File byte length.
    pub size: u64,
    /// Whole-file SHA-256.
    pub sha256: String,
}

/// The outcome of a bounded transfer attempt.
#[derive(Debug, Serialize)]
pub struct RunReport {
    /// Updated task snapshot.
    pub task: Task,
    /// Chunks written to the backend in this attempt.
    pub written_chunks: u64,
    /// Previously recorded chunks checked and reused in this attempt.
    pub reused_chunks: u64,
}

/// Progress reported after a chunk has been recorded in the local repository.
#[derive(Debug, Clone, Serialize)]
pub struct TransferProgress {
    /// Repository-local task identifier.
    pub task_id: i64,
    /// Source bytes checked and processed during this attempt.
    pub processed_bytes: u64,
    /// Total expected source size.
    pub total_bytes: u64,
    /// Chunks checked and processed during this attempt, including reused chunks.
    pub processed_chunks: u64,
}
