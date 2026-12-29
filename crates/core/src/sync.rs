//! Virtual-directory-tree synchronization profiles, plans and difference logs.
//!
//! Synchronization never creates Telegram chats or topics: files map to the
//! existing virtual tree under a configured destination root. Planning always
//! records a difference log before execution. Missing or unreadable source
//! roots fail planning without producing deletion actions. Mirror and two-way
//! deletions require the profile to allow deletion and pass a bulk-deletion
//! safety gate before execution.

use super::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{SystemTime, UNIX_EPOCH};

/// Direction and deletion semantics of a sync profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncMode {
    /// Upload new or changed local files; never delete remote files.
    Backup,
    /// Make the remote destination match the local tree; remote extras are
    /// deleted only when the profile allows deletion and passes safety checks.
    Mirror,
    /// Propagate changes in both directions using a per-profile baseline;
    /// conflicting changes are preserved as conflict entries for manual review.
    TwoWay,
}

impl SyncMode {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "backup" => Ok(Self::Backup),
            "mirror" => Ok(Self::Mirror),
            "two_way" => Ok(Self::TwoWay),
            _ => Err(Error::Integrity("unknown sync mode".into())),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Backup => "backup",
            Self::Mirror => "mirror",
            Self::TwoWay => "two_way",
        }
    }
}

/// Lifecycle state of a sync run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncRunStatus {
    /// Planned and ready to execute.
    Planned,
    /// Plan contains bulk deletions that require explicit confirmation.
    NeedsConfirmation,
    /// Execution is in progress.
    Running,
    /// All planned actions completed (conflicts and skips may be recorded).
    Completed,
    /// Some actions failed while others completed.
    Partial,
    /// Planning or execution failed before completing actions.
    Failed,
    /// Explicitly cancelled.
    Cancelled,
}

impl SyncRunStatus {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "planned" => Ok(Self::Planned),
            "needs_confirmation" => Ok(Self::NeedsConfirmation),
            "running" => Ok(Self::Running),
            "completed" => Ok(Self::Completed),
            "partial" => Ok(Self::Partial),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            _ => Err(Error::Integrity("unknown sync run status".into())),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Planned => "planned",
            Self::NeedsConfirmation => "needs_confirmation",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Partial => "partial",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

/// One planned synchronization action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncDiffAction {
    /// Upload a local file to the remote destination.
    Upload,
    /// Download a remote version to the local source tree.
    Download,
    /// Delete a remote version that is absent from the local tree.
    DeleteRemote,
    /// Move a local file to the repository sync trash.
    DeleteLocal,
    /// Preserve both sides and require manual conflict resolution.
    Conflict,
    /// Record a skipped candidate, such as a deletion with deletion disabled.
    Skip,
}

impl SyncDiffAction {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "upload" => Ok(Self::Upload),
            "download" => Ok(Self::Download),
            "delete_remote" => Ok(Self::DeleteRemote),
            "delete_local" => Ok(Self::DeleteLocal),
            "conflict" => Ok(Self::Conflict),
            "skip" => Ok(Self::Skip),
            _ => Err(Error::Integrity("unknown sync action".into())),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Upload => "upload",
            Self::Download => "download",
            Self::DeleteRemote => "delete_remote",
            Self::DeleteLocal => "delete_local",
            Self::Conflict => "conflict",
            Self::Skip => "skip",
        }
    }
}

/// Execution state of one difference-log entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncDiffStatus {
    /// Waiting for execution.
    Planned,
    /// Currently executing.
    Running,
    /// Completed successfully.
    Done,
    /// Execution failed.
    Failed,
    /// Not executed (conflict or skipped candidate).
    Skipped,
}

impl SyncDiffStatus {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "planned" => Ok(Self::Planned),
            "running" => Ok(Self::Running),
            "done" => Ok(Self::Done),
            "failed" => Ok(Self::Failed),
            "skipped" => Ok(Self::Skipped),
            _ => Err(Error::Integrity("unknown sync diff status".into())),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Planned => "planned",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }
}

/// Manual resolution applied to the next two-way conflict on one path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncConflictResolution {
    /// Upload the local version, replacing the remote version.
    KeepLocal,
    /// Download the remote version, replacing the local file after preserving it in sync trash.
    KeepRemote,
}

impl SyncConflictResolution {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "keep_local" => Ok(Self::KeepLocal),
            "keep_remote" => Ok(Self::KeepRemote),
            _ => Err(Error::Integrity("unknown sync conflict resolution".into())),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::KeepLocal => "keep_local",
            Self::KeepRemote => "keep_remote",
        }
    }
}

/// Persisted manual conflict resolution for one profile path.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SyncConflictResolutionEntry {
    /// Profile owning the pending resolution.
    pub profile_id: i64,
    /// Relative path inside the sync root.
    pub relative_path: String,
    /// Resolution applied when this path next conflicts.
    pub resolution: SyncConflictResolution,
    /// Last update time in Unix seconds.
    pub updated_at: u64,
}

/// Configuration for creating or updating a sync profile.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncProfileInput {
    /// Human-readable unique profile name.
    pub name: String,
    /// Local source directory path.
    pub local_root: String,
    /// Virtual destination root under the existing directory tree.
    pub destination_root: String,
    /// Synchronization mode.
    pub mode: SyncMode,
    /// Allow deletion actions for mirror or two-way modes.
    pub allow_delete: bool,
    /// Allow bulk deletion beyond the safety threshold without extra confirmation.
    pub allow_mass_delete: bool,
    /// Optional automatic run interval in seconds (1 to 604800).
    pub interval_seconds: Option<u64>,
    /// Optional daily local wall-clock time in `HH:MM` (24-hour).
    #[serde(default)]
    pub schedule_time: Option<String>,
    /// Optional five-field local-time cron expression
    /// (`minute hour day-of-month month day-of-week`).
    #[serde(default)]
    pub schedule_cron: Option<String>,
    /// Optional relative-path include glob patterns. Empty means include all.
    #[serde(default)]
    pub include_patterns: Vec<String>,
    /// Optional relative-path exclude glob patterns. Excludes override includes.
    #[serde(default)]
    pub exclude_patterns: Vec<String>,
    /// Whether scheduled runs are enabled.
    pub enabled: bool,
}

/// A persisted synchronization profile.
#[derive(Debug, Clone, Serialize)]
pub struct SyncProfile {
    /// Repository-local profile identifier.
    pub id: i64,
    /// Unique profile name.
    pub name: String,
    /// Local source directory path.
    pub local_root: String,
    /// Virtual destination root.
    pub destination_root: String,
    /// Synchronization mode.
    pub mode: SyncMode,
    /// Whether deletion actions are permitted.
    pub allow_delete: bool,
    /// Whether bulk deletions are pre-authorized.
    pub allow_mass_delete: bool,
    /// Optional scheduled interval in seconds.
    pub interval_seconds: Option<u64>,
    /// Optional daily local wall-clock time in `HH:MM`.
    pub schedule_time: Option<String>,
    /// Optional five-field local-time cron expression.
    pub schedule_cron: Option<String>,
    /// Relative-path include glob patterns.
    pub include_patterns: Vec<String>,
    /// Relative-path exclude glob patterns.
    pub exclude_patterns: Vec<String>,
    /// Whether automatic scheduling is enabled.
    pub enabled: bool,
    /// Creation time in Unix seconds.
    pub created_at: u64,
    /// Last update time in Unix seconds.
    pub updated_at: u64,
    /// Last plan/run time in Unix seconds.
    pub last_run_at: Option<u64>,
    /// Last observed run status.
    pub last_status: Option<String>,
}

/// One persisted sync run.
#[derive(Debug, Clone, Serialize)]
pub struct SyncRun {
    /// Repository-local run identifier.
    pub id: i64,
    /// Profile that produced the run.
    pub profile_id: i64,
    /// Mode captured at planning time.
    pub mode: SyncMode,
    /// Current run status.
    pub status: SyncRunStatus,
    /// Planning time in Unix seconds.
    pub planned_at: u64,
    /// Execution start time in Unix seconds.
    pub started_at: Option<u64>,
    /// Finish time in Unix seconds.
    pub finished_at: Option<u64>,
    /// Number of local files scanned.
    pub local_files: u64,
    /// Number of remote versions observed under the destination.
    pub remote_files: u64,
    /// Planned upload count.
    pub uploads: u64,
    /// Planned download count.
    pub downloads: u64,
    /// Planned remote deletion count.
    pub deletes_remote: u64,
    /// Planned local deletion count.
    pub deletes_local: u64,
    /// Conflict count.
    pub conflicts: u64,
    /// Failure description, if any.
    pub error: Option<String>,
}

/// One difference-log entry belonging to a sync run.
#[derive(Debug, Clone, Serialize)]
pub struct SyncDiffEntry {
    /// Difference entry identifier.
    pub id: i64,
    /// Parent run identifier.
    pub run_id: i64,
    /// Planned action.
    pub action: SyncDiffAction,
    /// Relative path inside the sync root.
    pub relative_path: String,
    /// Absolute local path for local actions.
    pub local_path: Option<String>,
    /// Virtual remote path for remote actions.
    pub remote_path: Option<String>,
    /// Human-readable reason for the action.
    pub reason: String,
    /// Local file size in bytes, when applicable.
    pub size: Option<u64>,
    /// Local content SHA-256, when applicable.
    pub local_sha256: Option<String>,
    /// Remote document/manifest SHA-256, when applicable.
    pub remote_sha256: Option<String>,
    /// Remote complete content SHA-256, when applicable.
    pub remote_content_sha256: Option<String>,
    /// Remote Telegram chat identifier, when applicable.
    pub remote_chat_id: Option<i64>,
    /// Remote Telegram message identifier, when applicable.
    pub remote_message_id: Option<i64>,
    /// Whether the remote version is multipart.
    pub remote_multipart: Option<bool>,
    /// Current entry status.
    pub status: SyncDiffStatus,
    /// Last execution failure description.
    pub error: Option<String>,
}

/// Result of planning one sync profile.
#[derive(Debug, Clone, Serialize)]
pub struct SyncPlan {
    /// Persisted run row.
    pub run: SyncRun,
    /// Persisted difference entries.
    pub entries: Vec<SyncDiffEntry>,
}

/// Baseline state for one previously synchronized relative path.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncStateEntry {
    /// Profile identifier.
    pub profile_id: i64,
    /// Case/NFC-folded relative path key.
    pub relative_key: String,
    /// Relative path display form.
    pub relative_path: String,
    /// Local content SHA-256 at last synchronization.
    pub local_sha256: String,
    /// Remote content SHA-256 at last synchronization.
    pub remote_sha256: String,
    /// Virtual remote path.
    pub remote_path: String,
    /// Last synchronization time in Unix seconds.
    pub synced_at: u64,
}

const MASS_DELETE_MIN_COUNT: u64 = 10;
const MASS_DELETE_RATIO_PERCENT: u64 = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
struct CronSchedule {
    minutes: u64,
    hours: u64,
    days_of_month: u64,
    months: u64,
    days_of_week: u64,
    dom_wildcard: bool,
    dow_wildcard: bool,
}

fn parse_cron_field(
    field: &str,
    minimum: u32,
    maximum: u32,
    allow_sunday_seven: bool,
) -> Result<(u64, bool)> {
    if field.is_empty() {
        return Err(Error::Invalid("cron field is empty".into()));
    }
    let wildcard = field == "*";
    let mut bits = 0_u64;
    for item in field.split(',') {
        if item.is_empty() {
            return Err(Error::Invalid("cron list contains an empty item".into()));
        }
        let (range, step) = match item.split_once('/') {
            Some((range, step)) => {
                let step = step
                    .parse::<u32>()
                    .ok()
                    .filter(|step| *step > 0)
                    .ok_or_else(|| Error::Invalid("cron step is invalid".into()))?;
                (range, step)
            }
            None => (item, 1),
        };
        let (start, end) = if range == "*" {
            (minimum, maximum)
        } else if let Some((start, end)) = range.split_once('-') {
            let start = start
                .parse::<u32>()
                .map_err(|_| Error::Invalid("cron range start is invalid".into()))?;
            let end = end
                .parse::<u32>()
                .map_err(|_| Error::Invalid("cron range end is invalid".into()))?;
            (start, end)
        } else {
            let start = range
                .parse::<u32>()
                .map_err(|_| Error::Invalid("cron value is invalid".into()))?;
            if item.contains('/') {
                (start, maximum)
            } else {
                (start, start)
            }
        };
        if start < minimum || end > maximum || start > end {
            return Err(Error::Invalid("cron field value is out of range".into()));
        }
        let mut value = start;
        while value <= end {
            let bit = if allow_sunday_seven && value == 7 {
                0
            } else {
                value
            };
            bits |= 1_u64 << bit;
            value = value
                .checked_add(step)
                .ok_or_else(|| Error::Invalid("cron step overflow".into()))?;
        }
    }
    if bits == 0 {
        return Err(Error::Invalid("cron field matches nothing".into()));
    }
    Ok((bits, wildcard))
}

impl CronSchedule {
    fn parse(expression: &str) -> Result<Self> {
        let fields: Vec<&str> = expression.split_whitespace().collect();
        if fields.len() != 5 {
            return Err(Error::Invalid(
                "cron schedule must contain five fields".into(),
            ));
        }
        let (minutes, _) = parse_cron_field(fields[0], 0, 59, false)?;
        let (hours, _) = parse_cron_field(fields[1], 0, 23, false)?;
        let (days_of_month, dom_wildcard) = parse_cron_field(fields[2], 1, 31, false)?;
        let (months, _) = parse_cron_field(fields[3], 1, 12, false)?;
        let (days_of_week, dow_wildcard) = parse_cron_field(fields[4], 0, 7, true)?;
        Ok(Self {
            minutes,
            hours,
            days_of_month,
            months,
            days_of_week,
            dom_wildcard,
            dow_wildcard,
        })
    }

    fn matches(&self, local: chrono::DateTime<chrono::Utc>) -> bool {
        use chrono::{Datelike, Timelike};
        if self.months & (1_u64 << local.month()) == 0 {
            return false;
        }
        let dom_match = self.days_of_month & (1_u64 << local.day()) != 0;
        let dow_match = self.days_of_week & (1_u64 << local.weekday().num_days_from_sunday()) != 0;
        let day_match = match (self.dom_wildcard, self.dow_wildcard) {
            (true, true) => true,
            (true, false) => dow_match,
            (false, true) => dom_match,
            (false, false) => dom_match || dow_match,
        };
        day_match
            && self.hours & (1_u64 << local.hour()) != 0
            && self.minutes & (1_u64 << local.minute()) != 0
    }

    fn due_at(
        &self,
        last_run_at: Option<u64>,
        now_seconds: u64,
        local_offset_seconds: i64,
    ) -> bool {
        let Ok(now) = i64::try_from(now_seconds) else {
            return false;
        };
        let local_now = now.saturating_add(local_offset_seconds);
        let current_minute = local_now.div_euclid(60);
        let earliest_minute = match last_run_at {
            Some(last) => {
                let last = i64::try_from(last).unwrap_or(i64::MAX);
                // Only minute boundaries strictly after the last run count.
                let after = last.saturating_add(1).saturating_sub(local_offset_seconds);
                let after_last = after.div_euclid(60) + i64::from(after.rem_euclid(60) != 0);
                let cap = current_minute.saturating_sub(366 * 24 * 60);
                after_last.max(cap)
            }
            None => {
                // Without history only catch up within the current local day.
                let local_midnight = local_now.div_euclid(86_400) * 86_400;
                let day_start = (local_midnight - local_offset_seconds).div_euclid(60);
                day_start.max(current_minute.saturating_sub(366 * 24 * 60))
            }
        };
        if earliest_minute > current_minute {
            return false;
        }
        let mut minute = current_minute;
        loop {
            let local_seconds = minute.saturating_mul(60);
            if let Some(local) = chrono::DateTime::from_timestamp(local_seconds, 0)
                && self.matches(local)
            {
                return true;
            }
            if minute <= earliest_minute {
                return false;
            }
            minute -= 1;
        }
    }
}

fn normalize_cron_schedule(value: Option<&str>) -> Result<Option<String>> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    CronSchedule::parse(value)?;
    Ok(Some(value.split_whitespace().collect::<Vec<_>>().join(" ")))
}

/// Return whether a five-field cron expression is due at `now_seconds`.
///
/// `local_offset_seconds` is the local UTC offset used to evaluate the
/// expression in local wall-clock time. A scheduled minute is due when it is
/// at or before now and after the previous run; with no previous run only the
/// current local day is considered.
pub fn cron_due_at(
    expression: &str,
    last_run_at: Option<u64>,
    now_seconds: u64,
    local_offset_seconds: i64,
) -> bool {
    let Ok(schedule) = CronSchedule::parse(expression) else {
        return false;
    };
    schedule.due_at(last_run_at, now_seconds, local_offset_seconds)
}

fn parse_schedule_time(value: &str) -> Result<(u32, u32)> {
    let bytes = value.as_bytes();
    if bytes.len() != 5
        || bytes[2] != b':'
        || !bytes[0].is_ascii_digit()
        || !bytes[1].is_ascii_digit()
        || !bytes[3].is_ascii_digit()
        || !bytes[4].is_ascii_digit()
    {
        return Err(Error::Invalid("sync schedule time must use HH:MM".into()));
    }
    let hour = u32::from(bytes[0] - b'0') * 10 + u32::from(bytes[1] - b'0');
    let minute = u32::from(bytes[3] - b'0') * 10 + u32::from(bytes[4] - b'0');
    if hour > 23 {
        return Err(Error::Invalid("sync schedule hour is invalid".into()));
    }
    if minute > 59 {
        return Err(Error::Invalid("sync schedule minute is invalid".into()));
    }
    Ok((hour, minute))
}

/// Determine whether a daily local wall-clock schedule is due at `now_seconds`
/// given the local UTC offset in seconds. The first run happens at the next
/// occurrence of the scheduled local time; subsequent runs happen once per
/// local day after that time.
pub fn schedule_due_at(
    schedule_time: &str,
    last_run_at: Option<u64>,
    now_seconds: u64,
    local_offset_seconds: i64,
) -> bool {
    let Ok((hour, minute)) = parse_schedule_time(schedule_time) else {
        return false;
    };
    let Ok(now) = i64::try_from(now_seconds) else {
        return false;
    };
    let scheduled_local_seconds = i64::from(hour) * 3600 + i64::from(minute) * 60;
    let local_now = now.saturating_add(local_offset_seconds);
    let local_today = local_now.div_euclid(86_400) * 86_400;
    let scheduled_today_utc = local_today + scheduled_local_seconds - local_offset_seconds;
    let reached_today = local_now.rem_euclid(86_400) >= scheduled_local_seconds;
    reached_today
        && last_run_at
            .is_none_or(|last| i64::try_from(last).is_ok_and(|last| last < scheduled_today_utc))
}

/// Evaluate interval and daily wall-clock schedules for a sync profile.
pub fn sync_profile_due(profile: &SyncProfile, now_seconds: u64) -> bool {
    let interval_due = profile.interval_seconds.is_some_and(|interval| {
        profile
            .last_run_at
            .is_none_or(|last| now_seconds.saturating_sub(last) >= interval)
    });
    let offset = i64::from(chrono::Local::now().offset().local_minus_utc());
    let schedule_due = profile
        .schedule_time
        .as_deref()
        .is_some_and(|time| schedule_due_at(time, profile.last_run_at, now_seconds, offset));
    let cron_due = profile.schedule_cron.as_deref().is_some_and(|expression| {
        cron_due_at(expression, profile.last_run_at, now_seconds, offset)
    });
    interval_due || schedule_due || cron_due
}

fn normalize_sync_pattern(value: &str) -> Result<String> {
    let value = value.trim().replace('\\', "/");
    let mut value = value.as_str();
    while let Some(rest) = value.strip_prefix("./") {
        value = rest;
    }
    let value = value.trim_start_matches('/').trim();
    if value.is_empty() || value.chars().count() > 512 || value.contains('\0') {
        return Err(Error::Invalid("sync filter pattern is invalid".into()));
    }
    if value.contains("**") && !value.contains("**/") && value != "**" {
        // A trailing `**` is still meaningful (everything below a prefix).
        if !value.ends_with("**") {
            return Err(Error::Invalid("sync filter pattern is invalid".into()));
        }
    }
    Ok(value.to_string())
}

fn normalize_sync_patterns(values: &[String]) -> Result<Vec<String>> {
    if values.len() > 200 {
        return Err(Error::Invalid(
            "sync profile may contain at most 200 filter patterns".into(),
        ));
    }
    let mut result = Vec::new();
    for value in values {
        let normalized = normalize_sync_pattern(value)?;
        if !result.contains(&normalized) {
            result.push(normalized);
        }
    }
    Ok(result)
}

fn glob_matches(pattern: &str, path: &str) -> bool {
    let pattern: Vec<char> = pattern.to_lowercase().chars().collect();
    let path: Vec<char> = path.to_lowercase().chars().collect();
    fn matches(
        pattern: &[char],
        path: &[char],
        p: usize,
        t: usize,
        memo: &mut std::collections::HashMap<(usize, usize), bool>,
    ) -> bool {
        if let Some(result) = memo.get(&(p, t)) {
            return *result;
        }
        let result = if p == pattern.len() {
            t == path.len()
        } else if pattern[p] == '*' {
            let double = p + 1 < pattern.len() && pattern[p + 1] == '*';
            let mut next = p + 1;
            while next < pattern.len() && pattern[next] == '*' {
                next += 1;
            }
            if double {
                if next < pattern.len() && pattern[next] == '/' {
                    // `**/` matches zero or more complete path segments.
                    matches(pattern, path, next + 1, t, memo)
                        || (t..path.len()).any(|index| {
                            path[index] == '/' && matches(pattern, path, next + 1, index + 1, memo)
                        })
                } else {
                    (t..=path.len()).any(|index| matches(pattern, path, next, index, memo))
                }
            } else {
                let mut matched = false;
                for index in t..=path.len() {
                    if index > t && path[index - 1] == '/' {
                        break;
                    }
                    if matches(pattern, path, next, index, memo) {
                        matched = true;
                        break;
                    }
                }
                matched
            }
        } else if t == path.len() {
            false
        } else if pattern[p] == '?' {
            path[t] != '/' && matches(pattern, path, p + 1, t + 1, memo)
        } else {
            pattern[p] == path[t] && matches(pattern, path, p + 1, t + 1, memo)
        };
        memo.insert((p, t), result);
        result
    }
    if !pattern.contains(&'/') {
        let basename = match path.iter().rposition(|character| *character == '/') {
            Some(index) => &path[index + 1..],
            None => path.as_slice(),
        };
        return matches(
            &pattern,
            basename,
            0,
            0,
            &mut std::collections::HashMap::new(),
        );
    }
    matches(&pattern, &path, 0, 0, &mut std::collections::HashMap::new())
}

fn path_selected(
    relative_path: &str,
    include_patterns: &[String],
    exclude_patterns: &[String],
) -> bool {
    if exclude_patterns
        .iter()
        .any(|pattern| glob_matches(pattern, relative_path))
    {
        return false;
    }
    include_patterns.is_empty()
        || include_patterns
            .iter()
            .any(|pattern| glob_matches(pattern, relative_path))
}

pub(crate) fn validate_profile_schedule_and_filters(input: &SyncProfileInput) -> Result<()> {
    if let Some(value) = input
        .schedule_time
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        parse_schedule_time(value)?;
    }
    normalize_cron_schedule(input.schedule_cron.as_deref())?;
    normalize_sync_patterns(&input.include_patterns)?;
    normalize_sync_patterns(&input.exclude_patterns)?;
    Ok(())
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Add manual conflict resolutions (schema v17).
pub(super) fn migrate_conflict_resolutions(connection: &mut Connection) -> Result<()> {
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version >= 17 {
        return Ok(());
    }
    let transaction = connection.transaction()?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS sync_conflict_resolutions (
            profile_id INTEGER NOT NULL REFERENCES sync_profiles(id) ON DELETE CASCADE,
            relative_key TEXT NOT NULL,
            relative_path TEXT NOT NULL,
            resolution TEXT NOT NULL CHECK(resolution IN ('keep_local','keep_remote')),
            updated_at INTEGER NOT NULL,
            PRIMARY KEY(profile_id, relative_key)
        );",
    )?;
    transaction.pragma_update(None, "user_version", 17)?;
    transaction.commit()?;
    Ok(())
}

/// Add cron scheduling and include/exclude filter columns (schema v15).
pub(super) fn migrate_schedules_and_filters(connection: &mut Connection) -> Result<()> {
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version >= 15 {
        return Ok(());
    }
    let transaction = connection.transaction()?;
    for (name, definition) in [
        ("schedule_cron", "TEXT"),
        ("include_patterns", "TEXT NOT NULL DEFAULT '[]'"),
        ("exclude_patterns", "TEXT NOT NULL DEFAULT '[]'"),
    ] {
        let exists: i64 = transaction.query_row(
            "SELECT count(*) FROM pragma_table_info('sync_profiles') WHERE name=?1",
            [name],
            |row| row.get(0),
        )?;
        if exists == 0 {
            transaction.execute(
                &format!("ALTER TABLE sync_profiles ADD COLUMN {name} {definition}"),
                [],
            )?;
        }
    }
    transaction.pragma_update(None, "user_version", 15)?;
    transaction.commit()?;
    Ok(())
}

pub(super) fn migrate(connection: &mut Connection) -> Result<()> {
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version >= 8 {
        return Ok(());
    }
    let transaction = connection.transaction()?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS sync_profiles (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL UNIQUE,
            local_root TEXT NOT NULL,
            destination_root TEXT NOT NULL,
            mode TEXT NOT NULL CHECK(mode IN ('backup','mirror','two_way')),
            allow_delete INTEGER NOT NULL DEFAULT 0,
            allow_mass_delete INTEGER NOT NULL DEFAULT 0,
            interval_seconds INTEGER,
            schedule_time TEXT,
            enabled INTEGER NOT NULL DEFAULT 1,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            last_run_at INTEGER,
            last_status TEXT
        );
        CREATE TABLE IF NOT EXISTS sync_state (
            profile_id INTEGER NOT NULL REFERENCES sync_profiles(id) ON DELETE CASCADE,
            relative_key TEXT NOT NULL,
            relative_path TEXT NOT NULL,
            local_sha256 TEXT NOT NULL,
            remote_sha256 TEXT NOT NULL,
            remote_path TEXT NOT NULL,
            synced_at INTEGER NOT NULL,
            PRIMARY KEY(profile_id,relative_key)
        );
        CREATE TABLE IF NOT EXISTS sync_runs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            profile_id INTEGER NOT NULL REFERENCES sync_profiles(id) ON DELETE CASCADE,
            mode TEXT NOT NULL,
            status TEXT NOT NULL CHECK(status IN ('planned','needs_confirmation','running','completed','partial','failed','cancelled')),
            planned_at INTEGER NOT NULL,
            started_at INTEGER,
            finished_at INTEGER,
            local_files INTEGER NOT NULL DEFAULT 0,
            remote_files INTEGER NOT NULL DEFAULT 0,
            uploads INTEGER NOT NULL DEFAULT 0,
            downloads INTEGER NOT NULL DEFAULT 0,
            deletes_remote INTEGER NOT NULL DEFAULT 0,
            deletes_local INTEGER NOT NULL DEFAULT 0,
            conflicts INTEGER NOT NULL DEFAULT 0,
            error TEXT
        );
        CREATE TABLE IF NOT EXISTS sync_diffs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            run_id INTEGER NOT NULL REFERENCES sync_runs(id) ON DELETE CASCADE,
            action TEXT NOT NULL CHECK(action IN ('upload','download','delete_remote','delete_local','conflict','skip')),
            relative_path TEXT NOT NULL,
            local_path TEXT,
            remote_path TEXT,
            reason TEXT NOT NULL,
            size INTEGER,
            local_sha256 TEXT,
            remote_sha256 TEXT,
            remote_content_sha256 TEXT,
            remote_chat_id INTEGER,
            remote_message_id INTEGER,
            remote_multipart INTEGER,
            status TEXT NOT NULL CHECK(status IN ('planned','running','done','failed','skipped')),
            error TEXT
        );
        CREATE INDEX IF NOT EXISTS sync_runs_profile ON sync_runs(profile_id,id);
        CREATE INDEX IF NOT EXISTS sync_diffs_run ON sync_diffs(run_id,id);",
    )?;
    transaction.pragma_update(None, "user_version", 8)?;
    transaction.commit()?;
    Ok(())
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn parse_enum<T>(
    index: usize,
    value: &str,
    parse: impl FnOnce(&str) -> Result<T>,
    message: &'static str,
) -> rusqlite::Result<T> {
    parse(value).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            Box::new(Error::Integrity(message.into())),
        )
    })
}

fn profile_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SyncProfile> {
    let mode: String = row.get(4)?;
    let mode = parse_enum(4, &mode, SyncMode::parse, "unknown sync mode")?;
    Ok(SyncProfile {
        id: row.get(0)?,
        name: row.get(1)?,
        local_root: row.get(2)?,
        destination_root: row.get(3)?,
        mode,
        allow_delete: row.get(5)?,
        allow_mass_delete: row.get(6)?,
        interval_seconds: row
            .get::<_, Option<i64>>(7)?
            .and_then(|value| u64::try_from(value).ok()),
        enabled: row.get(8)?,
        created_at: read_u64(row, 9)?,
        updated_at: read_u64(row, 10)?,
        last_run_at: row
            .get::<_, Option<i64>>(11)?
            .and_then(|value| u64::try_from(value).ok()),
        last_status: row.get(12)?,
        schedule_time: row.get(13)?,
        schedule_cron: row.get(14)?,
        include_patterns: serde_json::from_str(&row.get::<_, String>(15)?).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                15,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
        exclude_patterns: serde_json::from_str(&row.get::<_, String>(16)?).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                16,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
    })
}

const SELECT_PROFILE: &str = "SELECT id,name,local_root,destination_root,mode,allow_delete,allow_mass_delete,interval_seconds,enabled,created_at,updated_at,last_run_at,last_status,schedule_time,schedule_cron,include_patterns,exclude_patterns FROM sync_profiles";

fn run_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SyncRun> {
    let mode: String = row.get(2)?;
    let mode = parse_enum(2, &mode, SyncMode::parse, "unknown sync mode")?;
    let status: String = row.get(3)?;
    let status = parse_enum(3, &status, SyncRunStatus::parse, "unknown sync run status")?;
    Ok(SyncRun {
        id: row.get(0)?,
        profile_id: row.get(1)?,
        mode,
        status,
        planned_at: read_u64(row, 4)?,
        started_at: row
            .get::<_, Option<i64>>(5)?
            .and_then(|value| u64::try_from(value).ok()),
        finished_at: row
            .get::<_, Option<i64>>(6)?
            .and_then(|value| u64::try_from(value).ok()),
        local_files: read_u64(row, 7)?,
        remote_files: read_u64(row, 8)?,
        uploads: read_u64(row, 9)?,
        downloads: read_u64(row, 10)?,
        deletes_remote: read_u64(row, 11)?,
        deletes_local: read_u64(row, 12)?,
        conflicts: read_u64(row, 13)?,
        error: row.get(14)?,
    })
}

const SELECT_RUN: &str = "SELECT id,profile_id,mode,status,planned_at,started_at,finished_at,local_files,remote_files,uploads,downloads,deletes_remote,deletes_local,conflicts,error FROM sync_runs";

fn diff_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SyncDiffEntry> {
    let action: String = row.get(2)?;
    let action = parse_enum(2, &action, SyncDiffAction::parse, "unknown sync action")?;
    let status: String = row.get(15)?;
    let status = parse_enum(
        15,
        &status,
        SyncDiffStatus::parse,
        "unknown sync diff status",
    )?;
    Ok(SyncDiffEntry {
        id: row.get(0)?,
        run_id: row.get(1)?,
        action,
        relative_path: row.get(3)?,
        local_path: row.get(4)?,
        remote_path: row.get(5)?,
        reason: row.get(6)?,
        size: row
            .get::<_, Option<i64>>(7)?
            .and_then(|value| u64::try_from(value).ok()),
        local_sha256: row.get(8)?,
        remote_sha256: row.get(9)?,
        remote_content_sha256: row.get(10)?,
        remote_chat_id: row.get(11)?,
        remote_message_id: row.get(12)?,
        remote_multipart: row.get(13)?,
        status,
        error: row.get(14)?,
    })
}

const SELECT_DIFF: &str = "SELECT id,run_id,action,relative_path,local_path,remote_path,reason,size,local_sha256,remote_sha256,remote_content_sha256,remote_chat_id,remote_message_id,remote_multipart,error,status FROM sync_diffs";

struct LocalFile {
    relative_path: String,
    local_path: PathBuf,
    size: u64,
    sha256: String,
}

struct RemoteFile {
    relative_path: String,
    path: String,
    sha256: String,
    content_sha256: String,
    chat_id: i64,
    message_id: i64,
    multipart: bool,
}

fn is_link_like(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

fn hash_file(path: &Path) -> Result<(u64, String)> {
    let mut file = File::open(path)?;
    hash_reader(&mut file)
}

fn scan_local_tree(
    root: &Path,
    include_patterns: &[String],
    exclude_patterns: &[String],
) -> Result<BTreeMap<String, LocalFile>> {
    let mut files = BTreeMap::new();
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((directory, prefix)) = stack.pop() {
        let mut entries = fs::read_dir(&directory)?.collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let metadata = fs::symlink_metadata(&path)?;
            if is_link_like(&metadata) {
                return Err(Error::Invalid(
                    "sync source contains a symbolic link or junction".into(),
                ));
            }
            let name = entry.file_name();
            let name = name
                .to_str()
                .ok_or_else(|| Error::Invalid("sync source name is not UTF-8".into()))?;
            let mapped = map_component(name, "file").mapped;
            let relative = if prefix.is_empty() {
                mapped
            } else {
                format!("{prefix}/{mapped}")
            };
            if metadata.file_type().is_dir() {
                stack.push((path, relative));
            } else if metadata.file_type().is_file() {
                if !path_selected(&relative, include_patterns, exclude_patterns) {
                    continue;
                }
                let key = comparison_key(&relative);
                if files.contains_key(&key) {
                    return Err(Error::Conflict(relative));
                }
                let (size, sha256) = hash_file(&path)?;
                files.insert(
                    key,
                    LocalFile {
                        relative_path: relative,
                        local_path: path,
                        size,
                        sha256,
                    },
                );
            }
        }
    }
    Ok(files)
}

fn relative_under(path: &str, root: &str) -> Option<String> {
    let path_parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    let root_parts: Vec<&str> = root.split('/').filter(|part| !part.is_empty()).collect();
    if path_parts.len() <= root_parts.len() {
        return None;
    }
    if root_parts
        .iter()
        .zip(path_parts.iter())
        .all(|(left, right)| comparison_key(left) == comparison_key(right))
    {
        Some(path_parts[root_parts.len()..].join("/"))
    } else {
        None
    }
}

impl Engine {
    /// List sync profiles in identifier order.
    pub fn sync_profiles(&self) -> Result<Vec<SyncProfile>> {
        let mut statement = self
            .connection
            .prepare(&format!("{SELECT_PROFILE} ORDER BY id"))?;
        Ok(statement
            .query_map([], profile_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Return one sync profile.
    pub fn sync_profile(&self, id: i64) -> Result<SyncProfile> {
        self.connection
            .query_row(&format!("{SELECT_PROFILE} WHERE id=?1"), [id], profile_row)
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("sync profile {id}")))
    }

    /// Create or update a sync profile.
    pub fn save_sync_profile(
        &mut self,
        id: Option<i64>,
        input: &SyncProfileInput,
    ) -> Result<SyncProfile> {
        let name = input.name.trim();
        if name.is_empty() || name.chars().count() > 100 {
            return Err(Error::Invalid("sync profile name is invalid".into()));
        }
        let local_root = input.local_root.trim();
        if local_root.is_empty() || local_root.len() > 4096 {
            return Err(Error::Invalid("sync local root is invalid".into()));
        }
        let destination_root = normalize_path(&input.destination_root)?;
        if input
            .interval_seconds
            .is_some_and(|seconds| !(1..=604_800).contains(&seconds))
        {
            return Err(Error::Invalid(
                "sync interval must be between 1 and 604800 seconds".into(),
            ));
        }
        let schedule_time = match input
            .schedule_time
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            Some(value) => {
                let (hour, minute) = parse_schedule_time(value)?;
                Some(format!("{hour:02}:{minute:02}"))
            }
            None => None,
        };
        let schedule_cron = normalize_cron_schedule(input.schedule_cron.as_deref())?;
        let include_patterns = normalize_sync_patterns(&input.include_patterns)?;
        let exclude_patterns = normalize_sync_patterns(&input.exclude_patterns)?;
        let include_json = serde_json::to_string(&include_patterns)
            .map_err(|_| Error::Invalid("sync include patterns are invalid".into()))?;
        let exclude_json = serde_json::to_string(&exclude_patterns)
            .map_err(|_| Error::Invalid("sync exclude patterns are invalid".into()))?;
        let now = now_seconds();
        match id {
            Some(id) => {
                let changed = self.connection.execute(
                    "UPDATE sync_profiles SET name=?2,local_root=?3,destination_root=?4,mode=?5,allow_delete=?6,allow_mass_delete=?7,interval_seconds=?8,enabled=?9,updated_at=?10,schedule_time=?11,schedule_cron=?12,include_patterns=?13,exclude_patterns=?14 WHERE id=?1",
                    params![
                        id,
                        name,
                        local_root,
                        destination_root,
                        input.mode.as_str(),
                        input.allow_delete,
                        input.allow_mass_delete,
                        input.interval_seconds.map(|value| value as i64),
                        input.enabled,
                        now as i64,
                        schedule_time,
                        schedule_cron,
                        include_json,
                        exclude_json
                    ],
                )?;
                if changed == 0 {
                    return Err(Error::NotFound(format!("sync profile {id}")));
                }
                self.sync_profile(id)
            }
            None => {
                self.connection.execute(
                    "INSERT INTO sync_profiles(name,local_root,destination_root,mode,allow_delete,allow_mass_delete,interval_seconds,enabled,created_at,updated_at,schedule_time,schedule_cron,include_patterns,exclude_patterns) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?9,?10,?11,?12,?13)",
                    params![
                        name,
                        local_root,
                        destination_root,
                        input.mode.as_str(),
                        input.allow_delete,
                        input.allow_mass_delete,
                        input.interval_seconds.map(|value| value as i64),
                        input.enabled,
                        now as i64,
                        schedule_time,
                        schedule_cron,
                        include_json,
                        exclude_json
                    ],
                )?;
                self.sync_profile(self.connection.last_insert_rowid())
            }
        }
    }

    /// Delete a sync profile together with its baseline, runs and diff logs.
    pub fn delete_sync_profile(&mut self, id: i64) -> Result<()> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "DELETE FROM sync_diffs WHERE run_id IN (SELECT id FROM sync_runs WHERE profile_id=?1)",
            [id],
        )?;
        transaction.execute("DELETE FROM sync_runs WHERE profile_id=?1", [id])?;
        transaction.execute("DELETE FROM sync_state WHERE profile_id=?1", [id])?;
        let changed = transaction.execute("DELETE FROM sync_profiles WHERE id=?1", [id])?;
        if changed == 0 {
            return Err(Error::NotFound(format!("sync profile {id}")));
        }
        transaction.commit()?;
        Ok(())
    }

    /// List baseline state entries for a profile.
    pub fn sync_states(&self, profile_id: i64) -> Result<Vec<SyncStateEntry>> {
        let mut statement = self.connection.prepare(
            "SELECT profile_id,relative_key,relative_path,local_sha256,remote_sha256,remote_path,synced_at FROM sync_state WHERE profile_id=?1 ORDER BY relative_key",
        )?;
        Ok(statement
            .query_map([profile_id], |row| {
                Ok(SyncStateEntry {
                    profile_id: row.get(0)?,
                    relative_key: row.get(1)?,
                    relative_path: row.get(2)?,
                    local_sha256: row.get(3)?,
                    remote_sha256: row.get(4)?,
                    remote_path: row.get(5)?,
                    synced_at: read_u64(row, 6)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Upsert baseline state for a successfully synchronized path.
    pub fn record_sync_state(
        &mut self,
        profile_id: i64,
        relative_path: &str,
        local_sha256: &str,
        remote_sha256: &str,
        remote_path: &str,
    ) -> Result<()> {
        if !valid_sha256(local_sha256) || !valid_sha256(remote_sha256) {
            return Err(Error::Invalid("invalid sync state digest".into()));
        }
        let normalized = normalize_path(&format!("/{relative_path}"))?;
        let relative_path = normalized.trim_start_matches('/');
        let key = comparison_key(relative_path);
        self.connection.execute(
            "INSERT INTO sync_state(profile_id,relative_key,relative_path,local_sha256,remote_sha256,remote_path,synced_at) VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(profile_id,relative_key) DO UPDATE SET relative_path=excluded.relative_path,local_sha256=excluded.local_sha256,remote_sha256=excluded.remote_sha256,remote_path=excluded.remote_path,synced_at=excluded.synced_at",
            params![
                profile_id,
                key,
                relative_path,
                local_sha256.to_ascii_lowercase(),
                remote_sha256.to_ascii_lowercase(),
                remote_path,
                now_seconds() as i64
            ],
        )?;
        // A synchronized path supersedes older deletion tombstones for it.
        self.connection.execute(
            "DELETE FROM sync_tombstones WHERE profile_id=?1 AND relative_key=?2",
            params![profile_id, key],
        )?;
        let details = serde_json::json!({
            "local_sha256": local_sha256.to_ascii_lowercase(),
            "remote_sha256": remote_sha256.to_ascii_lowercase(),
            "remote_path": remote_path,
        })
        .to_string();
        self.record_sync_event(
            profile_id,
            "baseline_updated",
            Some(relative_path),
            Some(local_sha256),
            None,
            &details,
        )?;
        Ok(())
    }

    fn sync_base_path(&self, sha256: &str) -> Result<PathBuf> {
        if !valid_sha256(sha256) {
            return Err(Error::Invalid("invalid sync base digest".into()));
        }
        Ok(self
            .root
            .join("sync-bases")
            .join(sha256.to_ascii_lowercase()))
    }

    /// Load a stored baseline content object for three-way text merge.
    /// Returns `None` when the base is absent or too large to merge.
    pub fn load_sync_base(&self, sha256: &str) -> Result<Option<Vec<u8>>> {
        let path = self.sync_base_path(sha256)?;
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        if !metadata.file_type().is_file() || metadata.len() > crate::merge::MAX_MERGE_BYTES as u64
        {
            return Ok(None);
        }
        let bytes = fs::read(&path)?;
        if !hex(&Sha256::digest(&bytes)).eq_ignore_ascii_case(sha256) {
            return Err(Error::Integrity("sync base digest mismatch".into()));
        }
        Ok(Some(bytes))
    }

    /// Store baseline content bytes by SHA-256 for future three-way merges.
    /// Existing content-addressed objects are reused idempotently.
    pub fn store_sync_base_bytes(&self, sha256: &str, bytes: &[u8]) -> Result<bool> {
        let destination = self.sync_base_path(sha256)?;
        if bytes.len() > crate::merge::MAX_MERGE_BYTES {
            return Ok(false);
        }
        if !hex(&Sha256::digest(bytes)).eq_ignore_ascii_case(sha256) {
            return Err(Error::Integrity("sync base digest mismatch".into()));
        }
        if destination.exists() {
            return Ok(false);
        }
        let directory = destination
            .parent()
            .ok_or_else(|| Error::Integrity("invalid sync base path".into()))?;
        fs::create_dir_all(directory)?;
        let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
        temporary.write_all(bytes)?;
        temporary.as_file().sync_all()?;
        match temporary.persist_noclobber(&destination) {
            Ok(_) => Ok(true),
            Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
            Err(error) => Err(error.error.into()),
        }
    }

    /// Store a file's baseline content by SHA-256 without loading it into memory.
    pub fn store_sync_base_file(&self, sha256: &str, source: &Path) -> Result<bool> {
        let destination = self.sync_base_path(sha256)?;
        let metadata = fs::symlink_metadata(source)?;
        if !metadata.file_type().is_file() || metadata.len() > crate::merge::MAX_MERGE_BYTES as u64
        {
            return Ok(false);
        }
        if destination.exists() {
            return Ok(false);
        }
        let directory = destination
            .parent()
            .ok_or_else(|| Error::Integrity("invalid sync base path".into()))?;
        fs::create_dir_all(directory)?;
        let mut input = File::open(source)?;
        let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0_u8; 1024 * 1024];
        loop {
            let count = input.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            temporary.write_all(&buffer[..count])?;
            hasher.update(&buffer[..count]);
        }
        if !hex(&hasher.finalize()).eq_ignore_ascii_case(sha256) {
            return Err(Error::Integrity("sync base digest mismatch".into()));
        }
        temporary.as_file().sync_all()?;
        match temporary.persist_noclobber(&destination) {
            Ok(_) => Ok(true),
            Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
            Err(error) => Err(error.error.into()),
        }
    }

    /// Remove baseline state for a path after deletion or conflict resolution.
    pub fn remove_sync_state(&mut self, profile_id: i64, relative_path: &str) -> Result<()> {
        let key = comparison_key(relative_path);
        self.connection.execute(
            "DELETE FROM sync_state WHERE profile_id=?1 AND relative_key=?2",
            params![profile_id, key],
        )?;
        Ok(())
    }

    fn remote_files_under(
        &self,
        destination_root: &str,
        include_patterns: &[String],
        exclude_patterns: &[String],
    ) -> Result<BTreeMap<String, RemoteFile>> {
        let mut remote = BTreeMap::new();
        for version in self.latest_remote_versions()? {
            let path = version.path;
            let Some(relative_path) = relative_under(&path, destination_root) else {
                continue;
            };
            if !path_selected(&relative_path, include_patterns, exclude_patterns) {
                continue;
            }
            let key = comparison_key(&relative_path);
            if remote
                .insert(
                    key,
                    RemoteFile {
                        relative_path,
                        path: path.clone(),
                        sha256: version.sha256,
                        content_sha256: version.content_sha256,
                        chat_id: version.chat_id,
                        message_id: version.message_id,
                        multipart: version.multipart,
                    },
                )
                .is_some()
            {
                return Err(Error::Conflict(path));
            }
        }
        Ok(remote)
    }

    /// Plan synchronization for a profile and persist the run and difference log.
    ///
    /// Missing or unreadable source roots return an error and never create
    /// deletion actions. Bulk deletions produce a `needs_confirmation` run
    /// unless the profile allows mass deletion or `force_mass_delete` is set.
    pub fn plan_sync(&mut self, profile_id: i64, force_mass_delete: bool) -> Result<SyncPlan> {
        let profile = self.sync_profile(profile_id)?;
        let local_root = PathBuf::from(&profile.local_root);
        let metadata = match fs::symlink_metadata(&local_root) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(Error::NotFound(format!(
                    "sync source root {}",
                    profile.local_root
                )));
            }
            Err(error) => return Err(error.into()),
        };
        if is_link_like(&metadata) || !metadata.file_type().is_dir() {
            return Err(Error::Invalid(
                "sync source root must be a readable directory".into(),
            ));
        }
        let canonical_local = local_root.canonicalize()?;
        let repository_root = self.root.canonicalize()?;
        if canonical_local == repository_root || canonical_local.starts_with(&repository_root) {
            return Err(Error::Invalid(
                "sync source root cannot be inside the repository".into(),
            ));
        }
        let destination_root = normalize_path(&profile.destination_root)?;
        let local_map = scan_local_tree(
            &canonical_local,
            &profile.include_patterns,
            &profile.exclude_patterns,
        )?;
        let remote_map = self.remote_files_under(
            &destination_root,
            &profile.include_patterns,
            &profile.exclude_patterns,
        )?;
        let baseline: BTreeMap<String, SyncStateEntry> = self
            .sync_states(profile_id)?
            .into_iter()
            .map(|entry| (entry.relative_key.clone(), entry))
            .collect();
        let tombstones: BTreeMap<String, SyncTombstone> = self
            .sync_tombstones(profile_id)?
            .into_iter()
            .map(|entry| (comparison_key(&entry.relative_path), entry))
            .collect();
        let mut keys = BTreeSet::new();
        keys.extend(local_map.keys().cloned());
        keys.extend(remote_map.keys().cloned());
        let mut entries: Vec<NewDiff> = Vec::new();
        let mut unchanged: Vec<(String, String, String, String)> = Vec::new();
        let (mut uploads, mut downloads, mut deletes_remote, mut deletes_local, mut conflicts) =
            (0_u64, 0_u64, 0_u64, 0_u64, 0_u64);
        for key in keys {
            let local = local_map.get(&key);
            let remote = remote_map.get(&key);
            let previous = baseline.get(&key);
            match (local, remote) {
                (Some(local), Some(remote)) if local.sha256 == remote.content_sha256 => {
                    unchanged.push((
                        local.relative_path.clone(),
                        local.sha256.clone(),
                        remote.content_sha256.clone(),
                        remote.path.clone(),
                    ));
                }
                (Some(local), Some(remote)) => {
                    let action = match profile.mode {
                        SyncMode::Backup | SyncMode::Mirror => {
                            Some((SyncDiffAction::Upload, "local_changed"))
                        }
                        SyncMode::TwoWay => match previous {
                            Some(previous) => {
                                let local_changed = local.sha256 != previous.local_sha256;
                                let remote_changed =
                                    remote.content_sha256 != previous.remote_sha256;
                                if local_changed && remote_changed {
                                    None
                                } else if local_changed {
                                    Some((SyncDiffAction::Upload, "local_changed"))
                                } else if remote_changed {
                                    Some((SyncDiffAction::Download, "remote_changed"))
                                } else {
                                    None
                                }
                            }
                            None => None,
                        },
                    };
                    match action {
                        Some((SyncDiffAction::Upload, reason)) => {
                            uploads += 1;
                            entries.push(NewDiff::upload(
                                &local.relative_path,
                                &local.local_path,
                                &remote.path,
                                reason,
                                local,
                            ));
                        }
                        Some((SyncDiffAction::Download, reason)) => {
                            downloads += 1;
                            entries.push(NewDiff::download(
                                &local.relative_path,
                                &local.local_path,
                                remote,
                                reason,
                            ));
                        }
                        _ => {
                            conflicts += 1;
                            let reason = if previous.is_some() {
                                "both_changed"
                            } else {
                                "both_created_different"
                            };
                            entries.push(NewDiff::conflict(
                                &local.relative_path,
                                &local.local_path,
                                remote,
                                reason,
                                local,
                            ));
                        }
                    }
                }
                (Some(local), None) => match profile.mode {
                    SyncMode::Backup | SyncMode::Mirror => {
                        uploads += 1;
                        let remote_path = format!("{destination_root}/{}", local.relative_path);
                        entries.push(NewDiff::upload(
                            &local.relative_path,
                            &local.local_path,
                            &remote_path,
                            "new_local",
                            local,
                        ));
                    }
                    SyncMode::TwoWay => match previous {
                        Some(previous) if local.sha256 == previous.local_sha256 => {
                            if profile.allow_delete {
                                deletes_local += 1;
                                entries.push(NewDiff::delete_local(
                                    &local.relative_path,
                                    &local.local_path,
                                    "remote_deleted",
                                    local,
                                ));
                            } else {
                                entries.push(NewDiff::skip(
                                    &local.relative_path,
                                    Some(&local.local_path),
                                    None,
                                    "remote_deleted_delete_disabled",
                                    Some(local),
                                    None,
                                ));
                            }
                        }
                        Some(_) => {
                            uploads += 1;
                            let remote_path = format!("{destination_root}/{}", local.relative_path);
                            entries.push(NewDiff::upload(
                                &local.relative_path,
                                &local.local_path,
                                &remote_path,
                                "local_modified_remote_deleted",
                                local,
                            ));
                        }
                        None if tombstones.get(&key).is_some_and(|tombstone| {
                            tombstone.side == TombstoneSide::Remote
                                && tombstone.content_sha256.as_deref()
                                    == Some(local.sha256.as_str())
                        }) =>
                        {
                            entries.push(NewDiff::skip(
                                &local.relative_path,
                                Some(&local.local_path),
                                None,
                                "remote_tombstone",
                                Some(local),
                                None,
                            ));
                        }
                        None => {
                            uploads += 1;
                            let remote_path = format!("{destination_root}/{}", local.relative_path);
                            entries.push(NewDiff::upload(
                                &local.relative_path,
                                &local.local_path,
                                &remote_path,
                                "new_local",
                                local,
                            ));
                        }
                    },
                },
                (None, Some(remote)) => match profile.mode {
                    SyncMode::Backup => {}
                    SyncMode::Mirror => {
                        if profile.allow_delete {
                            deletes_remote += 1;
                            entries.push(NewDiff::delete_remote(remote, "remote_extra"));
                        } else {
                            entries.push(NewDiff::skip(
                                &remote.relative_path,
                                None,
                                Some(&remote.path),
                                "delete_disabled",
                                None,
                                Some(remote),
                            ));
                        }
                    }
                    SyncMode::TwoWay => match previous {
                        Some(previous) if remote.content_sha256 == previous.remote_sha256 => {
                            if profile.allow_delete {
                                deletes_remote += 1;
                                entries.push(NewDiff::delete_remote(remote, "local_deleted"));
                            } else {
                                entries.push(NewDiff::skip(
                                    &remote.relative_path,
                                    None,
                                    Some(&remote.path),
                                    "local_deleted_delete_disabled",
                                    None,
                                    Some(remote),
                                ));
                            }
                        }
                        Some(_) => {
                            downloads += 1;
                            let destination = canonical_local.join(&remote.relative_path);
                            entries.push(NewDiff::download(
                                &remote.relative_path,
                                &destination,
                                remote,
                                "remote_modified_local_deleted",
                            ));
                        }
                        None if tombstones.get(&key).is_some_and(|tombstone| {
                            tombstone.side == TombstoneSide::Local
                                && tombstone.content_sha256.as_deref()
                                    == Some(remote.content_sha256.as_str())
                        }) =>
                        {
                            entries.push(NewDiff::skip(
                                &remote.relative_path,
                                None,
                                Some(&remote.path),
                                "local_tombstone",
                                None,
                                Some(remote),
                            ));
                        }
                        None => {
                            downloads += 1;
                            let destination = canonical_local.join(&remote.relative_path);
                            entries.push(NewDiff::download(
                                &remote.relative_path,
                                &destination,
                                remote,
                                "new_remote",
                            ));
                        }
                    },
                },
                (None, None) => {}
            }
        }
        let total_remote = remote_map.len() as u64;
        let baseline_count = baseline.len() as u64;
        let local_count = local_map.len() as u64;
        let delete_count = deletes_remote + deletes_local;
        let denominator = total_remote.max(baseline_count);
        let mass_delete_risk = delete_count > 0
            && !profile.allow_mass_delete
            && !force_mass_delete
            && (delete_count >= MASS_DELETE_MIN_COUNT
                || (denominator > 0
                    && delete_count.saturating_mul(100)
                        >= denominator.saturating_mul(MASS_DELETE_RATIO_PERCENT))
                || (local_count == 0 && baseline_count > 0));
        let status = if mass_delete_risk {
            SyncRunStatus::NeedsConfirmation
        } else {
            SyncRunStatus::Planned
        };
        let now = now_seconds();
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        // A new preview supersedes older unexecuted plans instead of leaving
        // orphan planned runs behind in the history.
        transaction.execute(
            "UPDATE sync_runs SET status='cancelled',finished_at=?2 WHERE profile_id=?1 AND status IN ('planned','needs_confirmation')",
            params![profile_id, now as i64],
        )?;
        for (relative_path, local_sha, remote_sha, remote_path) in &unchanged {
            let key = comparison_key(relative_path);
            transaction.execute(
                "INSERT INTO sync_state(profile_id,relative_key,relative_path,local_sha256,remote_sha256,remote_path,synced_at) VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(profile_id,relative_key) DO UPDATE SET relative_path=excluded.relative_path,local_sha256=excluded.local_sha256,remote_sha256=excluded.remote_sha256,remote_path=excluded.remote_path,synced_at=excluded.synced_at",
                params![profile_id, key, relative_path, local_sha, remote_sha, remote_path, now as i64],
            )?;
        }
        for (key, entry) in &baseline {
            if !local_map.contains_key(key)
                && !remote_map.contains_key(key)
                && path_selected(
                    &entry.relative_path,
                    &profile.include_patterns,
                    &profile.exclude_patterns,
                )
            {
                transaction.execute(
                    "DELETE FROM sync_state WHERE profile_id=?1 AND relative_key=?2",
                    params![profile_id, key],
                )?;
            }
        }
        transaction.execute(
            "INSERT INTO sync_runs(profile_id,mode,status,planned_at,local_files,remote_files,uploads,downloads,deletes_remote,deletes_local,conflicts) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![
                profile_id,
                profile.mode.as_str(),
                status.as_str(),
                now as i64,
                local_count as i64,
                total_remote as i64,
                uploads as i64,
                downloads as i64,
                deletes_remote as i64,
                deletes_local as i64,
                conflicts as i64
            ],
        )?;
        let run_id = transaction.last_insert_rowid();
        for entry in &entries {
            let diff_status = if entry.action == SyncDiffAction::Skip {
                SyncDiffStatus::Skipped
            } else {
                SyncDiffStatus::Planned
            };
            transaction.execute(
                "INSERT INTO sync_diffs(run_id,action,relative_path,local_path,remote_path,reason,size,local_sha256,remote_sha256,remote_content_sha256,remote_chat_id,remote_message_id,remote_multipart,status) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
                params![
                    run_id,
                    entry.action.as_str(),
                    entry.relative_path,
                    entry.local_path,
                    entry.remote_path,
                    entry.reason,
                    entry.size.map(|value| value as i64),
                    entry.local_sha256,
                    entry.remote_sha256,
                    entry.remote_content_sha256,
                    entry.remote_chat_id,
                    entry.remote_message_id,
                    entry.remote_multipart,
                    diff_status.as_str()
                ],
            )?;
        }
        transaction.execute(
            "UPDATE sync_profiles SET last_run_at=?2,last_status=?3 WHERE id=?1",
            params![profile_id, now as i64, status.as_str()],
        )?;
        transaction.commit()?;
        for (relative_path, local_sha, _remote_sha, _remote_path) in &unchanged {
            if let Some(local) = local_map.get(&comparison_key(relative_path)) {
                let _ = self.store_sync_base_file(local_sha, &local.local_path);
            }
        }
        let run = self.sync_run(run_id)?;
        let entries = self.sync_run_diffs(run_id)?;
        Ok(SyncPlan { run, entries })
    }

    /// Return one sync run.
    pub fn sync_run(&self, id: i64) -> Result<SyncRun> {
        self.connection
            .query_row(&format!("{SELECT_RUN} WHERE id=?1"), [id], run_row)
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("sync run {id}")))
    }

    /// List recent sync runs, optionally filtered by profile.
    pub fn sync_runs(&self, profile_id: Option<i64>) -> Result<Vec<SyncRun>> {
        let mut runs = Vec::new();
        match profile_id {
            Some(profile_id) => {
                let mut statement = self.connection.prepare(&format!(
                    "{SELECT_RUN} WHERE profile_id=?1 ORDER BY id DESC LIMIT 100"
                ))?;
                for run in statement.query_map([profile_id], run_row)? {
                    runs.push(run?);
                }
            }
            None => {
                let mut statement = self
                    .connection
                    .prepare(&format!("{SELECT_RUN} ORDER BY id DESC LIMIT 100"))?;
                for run in statement.query_map([], run_row)? {
                    runs.push(run?);
                }
            }
        }
        Ok(runs)
    }

    /// Return difference entries for a run.
    pub fn sync_run_diffs(&self, run_id: i64) -> Result<Vec<SyncDiffEntry>> {
        let mut statement = self
            .connection
            .prepare(&format!("{SELECT_DIFF} WHERE run_id=?1 ORDER BY id"))?;
        Ok(statement
            .query_map([run_id], diff_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Persist or clear the manual resolution for the next conflict on a path.
    pub fn set_sync_conflict_resolution(
        &mut self,
        profile_id: i64,
        relative_path: &str,
        resolution: Option<SyncConflictResolution>,
    ) -> Result<()> {
        self.sync_profile(profile_id)?;
        let normalized = normalize_path(&format!("/{relative_path}"))?;
        let relative_path = normalized.trim_start_matches('/');
        let key = comparison_key(relative_path);
        match resolution {
            Some(resolution) => {
                self.connection.execute(
                    "INSERT INTO sync_conflict_resolutions(profile_id,relative_key,relative_path,resolution,updated_at) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(profile_id,relative_key) DO UPDATE SET relative_path=excluded.relative_path,resolution=excluded.resolution,updated_at=excluded.updated_at",
                    params![
                        profile_id,
                        key,
                        relative_path,
                        resolution.as_str(),
                        now_seconds() as i64
                    ],
                )?;
            }
            None => {
                self.connection.execute(
                    "DELETE FROM sync_conflict_resolutions WHERE profile_id=?1 AND relative_key=?2",
                    params![profile_id, key],
                )?;
            }
        }
        Ok(())
    }

    /// Return the stored manual resolution for one path, if any.
    pub fn sync_conflict_resolution(
        &self,
        profile_id: i64,
        relative_path: &str,
    ) -> Result<Option<SyncConflictResolution>> {
        let normalized = normalize_path(&format!("/{relative_path}"))?;
        let relative_path = normalized.trim_start_matches('/');
        let key = comparison_key(relative_path);
        self.connection
            .query_row(
                "SELECT resolution FROM sync_conflict_resolutions WHERE profile_id=?1 AND relative_key=?2",
                params![profile_id, key],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .map(|value| SyncConflictResolution::parse(&value))
            .transpose()
    }

    /// List stored manual conflict resolutions for a profile.
    pub fn sync_conflict_resolutions(
        &self,
        profile_id: i64,
    ) -> Result<Vec<SyncConflictResolutionEntry>> {
        let mut statement = self.connection.prepare(
            "SELECT profile_id,relative_path,resolution,updated_at FROM sync_conflict_resolutions WHERE profile_id=?1 ORDER BY relative_path",
        )?;
        let mut entries = Vec::new();
        for row in statement.query_map([profile_id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })? {
            let (profile_id, relative_path, resolution, updated_at) = row?;
            entries.push(SyncConflictResolutionEntry {
                profile_id,
                relative_path,
                resolution: SyncConflictResolution::parse(&resolution)?,
                updated_at: u64::try_from(updated_at).unwrap_or_default(),
            });
        }
        Ok(entries)
    }

    /// Mark a planned run as running. Runs needing confirmation are rejected.
    pub fn start_sync_run(&mut self, run_id: i64) -> Result<SyncRun> {
        let run = self.sync_run(run_id)?;
        if run.status != SyncRunStatus::Planned {
            return Err(Error::Invalid(
                "sync run is not planned or requires confirmation".into(),
            ));
        }
        let now = now_seconds();
        self.connection.execute(
            "UPDATE sync_runs SET status='running',started_at=?2 WHERE id=?1",
            params![run_id, now as i64],
        )?;
        self.sync_run(run_id)
    }

    /// Update one difference entry's execution status.
    pub fn update_sync_diff(
        &mut self,
        diff_id: i64,
        status: SyncDiffStatus,
        error: Option<&str>,
    ) -> Result<()> {
        let changed = self.connection.execute(
            "UPDATE sync_diffs SET status=?2,error=?3 WHERE id=?1",
            params![diff_id, status.as_str(), error],
        )?;
        if changed == 0 {
            return Err(Error::NotFound(format!("sync diff {diff_id}")));
        }
        Ok(())
    }

    /// Finish a running sync run based on difference entry outcomes.
    pub fn finish_sync_run(&mut self, run_id: i64) -> Result<SyncRun> {
        let run = self.sync_run(run_id)?;
        let entries = self.sync_run_diffs(run_id)?;
        let failed = entries
            .iter()
            .filter(|entry| entry.status == SyncDiffStatus::Failed)
            .count() as u64;
        let completed = entries
            .iter()
            .filter(|entry| matches!(entry.status, SyncDiffStatus::Done | SyncDiffStatus::Skipped))
            .count() as u64;
        let status = if failed > 0 {
            if completed > 0 {
                SyncRunStatus::Partial
            } else {
                SyncRunStatus::Failed
            }
        } else {
            SyncRunStatus::Completed
        };
        let now = now_seconds();
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "UPDATE sync_runs SET status=?2,finished_at=?3 WHERE id=?1",
            params![run_id, status.as_str(), now as i64],
        )?;
        transaction.execute(
            "UPDATE sync_profiles SET last_run_at=?2,last_status=?3 WHERE id=?1",
            params![run.profile_id, now as i64, status.as_str()],
        )?;
        transaction.commit()?;
        let finished = self.sync_run(run_id)?;
        let details = serde_json::json!({
            "status": format!("{:?}", finished.status).to_ascii_lowercase(),
            "uploads": finished.uploads,
            "downloads": finished.downloads,
            "deletes_local": finished.deletes_local,
            "deletes_remote": finished.deletes_remote,
            "conflicts": finished.conflicts,
        })
        .to_string();
        self.record_sync_event(
            finished.profile_id,
            "run_completed",
            None,
            None,
            Some(run_id),
            &details,
        )?;
        Ok(finished)
    }

    /// Record a failed planning or execution attempt for a profile.
    pub fn record_sync_failure(&mut self, profile_id: i64, error: &str) -> Result<SyncRun> {
        let profile = self.sync_profile(profile_id)?;
        let now = now_seconds();
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "INSERT INTO sync_runs(profile_id,mode,status,planned_at,started_at,finished_at,error) VALUES(?1,?2,'failed',?3,?3,?3,?4)",
            params![profile_id, profile.mode.as_str(), now as i64, error],
        )?;
        let run_id = transaction.last_insert_rowid();
        transaction.execute(
            "UPDATE sync_profiles SET last_run_at=?2,last_status='failed' WHERE id=?1",
            params![profile_id, now as i64],
        )?;
        transaction.commit()?;
        self.sync_run(run_id)
    }
}

struct NewDiff {
    action: SyncDiffAction,
    relative_path: String,
    local_path: Option<String>,
    remote_path: Option<String>,
    reason: String,
    size: Option<u64>,
    local_sha256: Option<String>,
    remote_sha256: Option<String>,
    remote_content_sha256: Option<String>,
    remote_chat_id: Option<i64>,
    remote_message_id: Option<i64>,
    remote_multipart: Option<bool>,
}

impl NewDiff {
    fn upload(
        relative_path: &str,
        local_path: &Path,
        remote_path: &str,
        reason: &str,
        local: &LocalFile,
    ) -> Self {
        Self {
            action: SyncDiffAction::Upload,
            relative_path: relative_path.into(),
            local_path: Some(local_path.to_string_lossy().into_owned()),
            remote_path: Some(remote_path.into()),
            reason: reason.into(),
            size: Some(local.size),
            local_sha256: Some(local.sha256.clone()),
            remote_sha256: None,
            remote_content_sha256: None,
            remote_chat_id: None,
            remote_message_id: None,
            remote_multipart: None,
        }
    }

    fn download(relative_path: &str, local_path: &Path, remote: &RemoteFile, reason: &str) -> Self {
        Self {
            action: SyncDiffAction::Download,
            relative_path: relative_path.into(),
            local_path: Some(local_path.to_string_lossy().into_owned()),
            remote_path: Some(remote.path.clone()),
            reason: reason.into(),
            size: None,
            local_sha256: None,
            remote_sha256: Some(remote.sha256.clone()),
            remote_content_sha256: Some(remote.content_sha256.clone()),
            remote_chat_id: Some(remote.chat_id),
            remote_message_id: Some(remote.message_id),
            remote_multipart: Some(remote.multipart),
        }
    }

    fn delete_remote(remote: &RemoteFile, reason: &str) -> Self {
        Self {
            action: SyncDiffAction::DeleteRemote,
            relative_path: remote.relative_path.clone(),
            local_path: None,
            remote_path: Some(remote.path.clone()),
            reason: reason.into(),
            size: None,
            local_sha256: None,
            remote_sha256: Some(remote.sha256.clone()),
            remote_content_sha256: Some(remote.content_sha256.clone()),
            remote_chat_id: Some(remote.chat_id),
            remote_message_id: Some(remote.message_id),
            remote_multipart: Some(remote.multipart),
        }
    }

    fn delete_local(
        relative_path: &str,
        local_path: &Path,
        reason: &str,
        local: &LocalFile,
    ) -> Self {
        Self {
            action: SyncDiffAction::DeleteLocal,
            relative_path: relative_path.into(),
            local_path: Some(local_path.to_string_lossy().into_owned()),
            remote_path: None,
            reason: reason.into(),
            size: Some(local.size),
            local_sha256: Some(local.sha256.clone()),
            remote_sha256: None,
            remote_content_sha256: None,
            remote_chat_id: None,
            remote_message_id: None,
            remote_multipart: None,
        }
    }

    fn conflict(
        relative_path: &str,
        local_path: &Path,
        remote: &RemoteFile,
        reason: &str,
        local: &LocalFile,
    ) -> Self {
        Self {
            action: SyncDiffAction::Conflict,
            relative_path: relative_path.into(),
            local_path: Some(local_path.to_string_lossy().into_owned()),
            remote_path: Some(remote.path.clone()),
            reason: reason.into(),
            size: Some(local.size),
            local_sha256: Some(local.sha256.clone()),
            remote_sha256: Some(remote.sha256.clone()),
            remote_content_sha256: Some(remote.content_sha256.clone()),
            remote_chat_id: Some(remote.chat_id),
            remote_message_id: Some(remote.message_id),
            remote_multipart: Some(remote.multipart),
        }
    }

    fn skip(
        relative_path: &str,
        local_path: Option<&Path>,
        remote_path: Option<&str>,
        reason: &str,
        local: Option<&LocalFile>,
        remote: Option<&RemoteFile>,
    ) -> Self {
        Self {
            action: SyncDiffAction::Skip,
            relative_path: relative_path.into(),
            local_path: local_path.map(|path| path.to_string_lossy().into_owned()),
            remote_path: remote_path.map(str::to_string),
            reason: reason.into(),
            size: local.map(|file| file.size),
            local_sha256: local.map(|file| file.sha256.clone()),
            remote_sha256: remote.map(|file| file.sha256.clone()),
            remote_content_sha256: remote.map(|file| file.content_sha256.clone()),
            remote_chat_id: remote.map(|file| file.chat_id),
            remote_message_id: remote.map(|file| file.message_id),
            remote_multipart: remote.map(|file| file.multipart),
        }
    }
}
