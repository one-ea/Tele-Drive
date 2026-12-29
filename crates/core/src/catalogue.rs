//! Paginated local catalogue listing, filename search and lightweight overview.
//!
//! These queries run inside SQLite so the desktop WebView can render one
//! directory page without loading or sorting the whole repository catalogue.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use super::*;
use rusqlite::named_params;
use serde::{Deserialize, Serialize};

/// Largest directory page accepted by [`Engine::directory_children_page`].
pub const MAX_DIRECTORY_PAGE_SIZE: usize = 1000;
/// Largest search result window accepted by [`Engine::search_files`].
pub const MAX_FILE_SEARCH_LIMIT: usize = 500;
/// Largest task preview accepted by [`Engine::catalogue_overview`].
pub const MAX_TASK_PREVIEW: usize = 100;
/// Largest window returned by [`Engine::global_search`].
pub const MAX_GLOBAL_SEARCH_LIMIT: usize = 200;
/// Largest window returned by [`Engine::recent_files_page`].
pub const MAX_RECENT_PAGE_SIZE: usize = 100;
/// Maximum number of persisted recent-file entries kept per repository.
const MAX_RECENT_STORED: usize = 500;

/// The kind of an entry returned by catalogue listing or search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogueItemKind {
    /// A persisted or synthesized intermediate directory.
    Folder,
    /// A published file or a file in the writable staging overlay.
    File,
}

/// One child entry on a paginated directory page or in filename search results.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CatalogueItem {
    /// Final path component shown to the user.
    pub name: String,
    /// Canonical virtual path.
    pub path: String,
    /// Folder or file discriminator.
    pub kind: CatalogueItemKind,
    /// File byte length; `None` for folders.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// Staging overlay state when the row comes from `staging_files`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub staging_state: Option<StagingState>,
}

/// One window of a directory's direct children together with the total count.
#[derive(Debug, Clone, Serialize)]
pub struct DirectoryPage {
    /// Canonical directory path (stored casing when an explicit directory row exists).
    pub path: String,
    /// Zero-based offset of the first returned child.
    pub offset: u64,
    /// Effective page size after clamping.
    pub limit: u64,
    /// Total number of direct children (folders, implicit folders and files).
    pub total: u64,
    /// Requested window in deterministic folder-first name order.
    pub items: Vec<CatalogueItem>,
}

/// Result of a case-insensitive local filename search.
#[derive(Debug, Clone, Serialize)]
pub struct FileSearchResult {
    /// Trimmed search query that was applied.
    pub query: String,
    /// Effective result limit after clamping.
    pub limit: u64,
    /// Total local files whose filename contains the query.
    pub total: u64,
    /// First `limit` matches in canonical `path_key` order.
    pub items: Vec<CatalogueItem>,
}

/// Lightweight local catalogue counters and leading task rows for the UI shell.
#[derive(Debug, Clone, Serialize)]
pub struct CatalogueOverview {
    /// Persisted directory rows.
    pub directories: u64,
    /// Published local files.
    pub files: u64,
    /// Writable staging overlay entries.
    pub staging: u64,
    /// All transfer tasks.
    pub tasks: u64,
    /// Tasks whose state is `completed`.
    pub completed_tasks: u64,
    /// First `task_limit` tasks in creation order for the transfer drawer.
    pub task_items: Vec<Task>,
}

/// Largest task page accepted by [`Engine::task_page`].
const MAX_TASK_PAGE_SIZE: usize = 200;

/// State filter applied to paginated task listing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatusFilter {
    /// Every task regardless of state.
    All,
    /// Tasks that are queued or uploading.
    Active,
    /// Tasks paused at a durable chunk boundary.
    Paused,
    /// Tasks whose most recent attempt failed.
    Failed,
    /// Tasks whose file has been published.
    Completed,
    /// Tasks cancelled without publishing a file.
    Cancelled,
}

/// Whole-repository task counters grouped by state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TaskCounts {
    /// Total number of tasks.
    pub all: u64,
    /// Combined count of queued and uploading tasks.
    pub active: u64,
    /// Tasks in the `paused` state.
    pub paused: u64,
    /// Tasks in the `failed` state.
    pub failed: u64,
    /// Tasks in the `completed` state.
    pub completed: u64,
    /// Tasks in the `cancelled` state.
    pub cancelled: u64,
}

/// One persisted task enriched with its source path and durable chunk progress.
#[derive(Debug, Clone, Serialize)]
pub struct TaskListItem {
    /// Persisted task fields, flattened into the serialized object.
    #[serde(flatten)]
    pub task: Task,
    /// Source file path recorded when the task was queued.
    pub source: String,
    /// Bytes covered by durably recorded chunks.
    pub processed_bytes: u64,
    /// Chunks expected for the task size and chunk size.
    pub total_chunks: u64,
}

/// One filtered window of tasks together with global counters.
#[derive(Debug, Clone, Serialize)]
pub struct TaskPage {
    /// Requested task rows, newest first.
    pub items: Vec<TaskListItem>,
    /// Zero-based offset of the first returned row.
    pub offset: u64,
    /// Effective page size after clamping.
    pub limit: u64,
    /// Total tasks matching the status filter.
    pub total: u64,
    /// Whole-repository task counters by state.
    pub counts: TaskCounts,
}

/// Scope selector for unified global file search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GlobalSearchScope {
    /// Search local files, remote versions and imported references together.
    All,
    /// Local published files plus the writable staging overlay.
    Local,
    /// Latest remote version per virtual path.
    Remote,
    /// Imported Telegram file references.
    Imported,
}

impl GlobalSearchScope {
    /// Parse a snake_case scope string supplied over IPC or the CLI.
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "all" => Ok(Self::All),
            "local" => Ok(Self::Local),
            "remote" => Ok(Self::Remote),
            "imported" => Ok(Self::Imported),
            _ => Err(Error::Invalid("unknown global search scope".into())),
        }
    }
}

/// Which catalogue a file result belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchItemSource {
    /// Local published or staged file.
    Local,
    /// Remote virtual-tree file.
    Remote,
    /// Imported Telegram reference.
    Imported,
}

/// One file row in global search results or the recent-files page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GlobalSearchItem {
    /// Origin of this entry.
    pub source: SearchItemSource,
    /// File name without parent directories.
    pub name: String,
    /// Virtual path (or mapped import path).
    pub path: String,
    /// Byte size when recorded (remote version metadata has no size).
    pub size: Option<u64>,
    /// Staging overlay state when applicable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub staging_state: Option<StagingState>,
    /// Latest remote version number when `source` is `remote`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<u64>,
    /// Import identifier when `source` is `imported`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub import_id: Option<i64>,
    /// Source chat title when `source` is `imported`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_title: Option<String>,
    /// Availability status when `source` is `imported`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// Source message timestamp for imported references, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<u64>,
    /// Last recent-use time in Unix seconds (recent page only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_at: Option<u64>,
    /// Last recent-use action (`open`, `preview` or `download`; recent page only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_action: Option<String>,
}

/// One paginated window of global search results with per-source counts.
#[derive(Debug, Clone, Serialize)]
pub struct GlobalSearchPage {
    /// Trimmed query string.
    pub query: String,
    /// Scope applied to the returned window.
    pub scope: GlobalSearchScope,
    /// Zero-based offset of the window.
    pub offset: u64,
    /// Effective page size after clamping.
    pub limit: u64,
    /// Number of matches inside the selected scope.
    pub total: u64,
    /// Local matches for the query regardless of selected scope.
    pub local_total: u64,
    /// Remote matches for the query regardless of selected scope.
    pub remote_total: u64,
    /// Imported-reference matches regardless of selected scope.
    pub imported_total: u64,
    /// Matching items for this window.
    pub items: Vec<GlobalSearchItem>,
}

/// One paginated window of recent file activity.
#[derive(Debug, Clone, Serialize)]
pub struct RecentFilePage {
    /// Zero-based offset of the window.
    pub offset: u64,
    /// Effective page size after clamping.
    pub limit: u64,
    /// Total live recent entries (entries whose files disappeared are omitted).
    pub total: u64,
    /// Ordered recent entries, most recently active first.
    pub items: Vec<GlobalSearchItem>,
}

struct CandidateMatch {
    source: SearchItemSource,
    path_key: String,
}

/// Add persisted recent-file activity (schema v18).
pub(super) fn migrate_recent_files(connection: &mut Connection) -> Result<()> {
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version >= 18 {
        return Ok(());
    }
    let transaction = connection.transaction()?;
    transaction.execute_batch(
        "CREATE TABLE IF NOT EXISTS recent_files (
            path_key TEXT PRIMARY KEY,
            source TEXT NOT NULL CHECK(source IN ('local','remote')),
            path TEXT NOT NULL,
            action TEXT NOT NULL CHECK(action IN ('open','preview','download')),
            last_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS recent_files_last_at ON recent_files(last_at DESC);",
    )?;
    transaction.pragma_update(None, "user_version", 18)?;
    transaction.commit()?;
    Ok(())
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Builds a LIKE pattern that matches `literal` as a prefix, escaping the
/// wildcard characters `%` and `_` and the escape character itself.
fn escape_like(literal: &str) -> String {
    let mut escaped = String::with_capacity(literal.len());
    for character in literal.chars() {
        if matches!(character, '\\' | '%' | '_') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

/// Returns an exclusive upper bound for a directory prefix ending in `/`.
///
/// Valid normalised paths only contain characters before the `/` terminator;
/// replacing that final `/` with `0` yields a lexicographic boundary such that
/// `prefix <= path_key < upper` is equivalent to `path_key` starting with
/// `prefix`, while allowing SQLite to use the unique `path_key` index.
fn prefix_upper_bound(prefix: &str) -> String {
    let mut upper = prefix.to_string();
    upper.pop();
    upper.push('0');
    upper
}

fn optional_u64(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<Option<u64>> {
    let value: Option<i64> = row.get(index)?;
    match value {
        None => Ok(None),
        Some(value) => u64::try_from(value)
            .map(Some)
            .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(index, value)),
    }
}

fn optional_staging_state(
    row: &rusqlite::Row<'_>,
    index: usize,
) -> rusqlite::Result<Option<StagingState>> {
    let raw: Option<String> = row.get(index)?;
    match raw {
        None => Ok(None),
        Some(value) => StagingState::parse(&value).map(Some).map_err(|_| {
            rusqlite::Error::FromSqlConversionFailure(
                index,
                rusqlite::types::Type::Text,
                Box::new(Error::Integrity("unknown staging state".into())),
            )
        }),
    }
}

fn item_from_columns(
    row: &rusqlite::Row<'_>,
    path_index: usize,
    name_index: usize,
    kind_index: usize,
    size_index: usize,
    staging_index: usize,
) -> rusqlite::Result<CatalogueItem> {
    let kind = match row.get::<_, i64>(kind_index)? {
        0 => CatalogueItemKind::Folder,
        1 => CatalogueItemKind::File,
        other => {
            return Err(rusqlite::Error::FromSqlConversionFailure(
                kind_index,
                rusqlite::types::Type::Integer,
                Box::new(Error::Integrity(format!(
                    "unknown catalogue item kind {other}"
                ))),
            ));
        }
    };
    let is_folder = matches!(kind, CatalogueItemKind::Folder);
    Ok(CatalogueItem {
        name: row.get(name_index)?,
        path: row.get(path_index)?,
        kind,
        size: if is_folder {
            None
        } else {
            optional_u64(row, size_index)?
        },
        staging_state: if is_folder {
            None
        } else {
            optional_staging_state(row, staging_index)?
        },
    })
}

/// Builds the common table expression used by directory listing.
///
/// Precedence mirrors the desktop `loadLocalCatalogue` merge: directories are
/// inserted first, files overwrite them, and staging overlay rows overwrite both
/// on the same lowercased `path_key` (priority 2 < 1 < 0 wins, synthesized
/// intermediate folders have priority 3). Deeper rows synthesize missing
/// intermediate folders only when no explicit directory row exists.
fn directory_entries_cte() -> String {
    let deeper_keys = |table: &str| {
        format!(
            "SELECT substr({table}.path_key, :key_len + 1,
                           instr(substr({table}.path_key, :key_len + 1), '/') - 1) AS first_key
             FROM {table}
             WHERE {table}.path_key >= :prefix_key
               AND {table}.path_key < :prefix_upper
               AND {table}.path_key LIKE :prefix_like ESCAPE '\\'
               AND instr(substr({table}.path_key, :key_len + 1), '/') > 0"
        )
    };
    // Synthesized folders only need the original-cased component name when no
    // explicit directory row exists. Resolving names lazily keeps root and hot
    // directory pages on covering path_key index scans instead of reading every
    // deeper file's `path` column.
    let implicit_branch = "SELECT :prefix_key || first_key,
                                  :prefix_display || first_name,
                                  first_name,
                                  first_key,
                                  0,
                                  NULL,
                                  NULL,
                                  3
                           FROM missing_folders";
    format!(
        "WITH implicit_keys(first_key) AS (
             {}
             UNION
             {}
             UNION
             {}
         ),
         missing_folders(first_key, first_name) AS (
             SELECT k.first_key,
                    coalesce(
                        (SELECT substr(d.path, :display_len + 1,
                                       instr(substr(d.path, :display_len + 1), '/') - 1)
                         FROM directories d
                         WHERE d.path_key >= :prefix_key || k.first_key || '/'
                           AND d.path_key < :prefix_upper
                         ORDER BY d.path_key ASC
                         LIMIT 1),
                        (SELECT substr(f.path, :display_len + 1,
                                       instr(substr(f.path, :display_len + 1), '/') - 1)
                         FROM files f
                         WHERE f.path_key >= :prefix_key || k.first_key || '/'
                           AND f.path_key < :prefix_upper
                         ORDER BY f.path_key ASC
                         LIMIT 1),
                        (SELECT substr(s.path, :display_len + 1,
                                       instr(substr(s.path, :display_len + 1), '/') - 1)
                         FROM staging_files s
                         WHERE s.path_key >= :prefix_key || k.first_key || '/'
                           AND s.path_key < :prefix_upper
                         ORDER BY s.path_key ASC
                         LIMIT 1)
                    ) AS first_name
             FROM implicit_keys k
             WHERE NOT EXISTS (
                 SELECT 1 FROM directories d WHERE d.path_key = :prefix_key || k.first_key
             )
         ),
         raw_entries(path_key, path, name, name_key, kind, size, staging_state, priority) AS (
             SELECT d.path_key,
                    d.path,
                    substr(d.path, :display_len + 1),
                    substr(d.path_key, :key_len + 1),
                    0,
                    NULL,
                    NULL,
                    2
             FROM directories d
             WHERE d.path_key >= :prefix_key
               AND d.path_key < :prefix_upper
               AND d.path_key LIKE :prefix_like ESCAPE '\\'
               AND instr(substr(d.path_key, :key_len + 1), '/') = 0
             UNION ALL
             SELECT f.path_key,
                    f.path,
                    substr(f.path, :display_len + 1),
                    substr(f.path_key, :key_len + 1),
                    1,
                    f.size,
                    NULL,
                    1
             FROM files f
             WHERE f.path_key >= :prefix_key
               AND f.path_key < :prefix_upper
               AND f.path_key LIKE :prefix_like ESCAPE '\\'
               AND instr(substr(f.path_key, :key_len + 1), '/') = 0
               AND NOT EXISTS (SELECT 1 FROM staging_files s WHERE s.path_key = f.path_key)
             UNION ALL
             SELECT s.path_key,
                    s.path,
                    substr(s.path, :display_len + 1),
                    substr(s.path_key, :key_len + 1),
                    1,
                    s.size,
                    s.state,
                    0
             FROM staging_files s
             WHERE s.path_key >= :prefix_key
               AND s.path_key < :prefix_upper
               AND s.path_key LIKE :prefix_like ESCAPE '\\'
               AND instr(substr(s.path_key, :key_len + 1), '/') = 0
             UNION ALL
             {}
         ),
         deduped AS (
             SELECT path_key, path, name, name_key, kind, size, staging_state
             FROM (
                 SELECT path_key, path, name, name_key, kind, size, staging_state,
                        row_number() OVER (
                            PARTITION BY path_key
                            ORDER BY priority ASC, path COLLATE BINARY ASC, name COLLATE BINARY ASC
                        ) AS position
                 FROM raw_entries
             )
             WHERE position = 1
         )",
        deeper_keys("directories"),
        deeper_keys("files"),
        deeper_keys("staging_files"),
        implicit_branch
    )
}

impl Engine {
    /// List one directory's direct children in deterministic folder-first order.
    ///
    /// Ordering is folders first, then lowercased filename (`path_key` basename)
    /// byte order, then original filename and path. Browser `localeCompare` uses
    /// ICU collation (for example pinyin order for Chinese names), which SQLite
    /// does not provide; callers that need locale-aware ordering must reorder the
    /// returned page in the UI, accepting that page boundaries stay in this
    /// deterministic order.
    ///
    /// Paths are compared case-insensitively through the existing `path_key`
    /// columns. Precedence matches `loadLocalCatalogue` in the desktop UI:
    /// persisted directories and files are overlaid by `staging_files` on the
    /// same lowercased path, and deeper rows synthesize missing intermediate
    /// folders. `offset` is clamped to valid page bounds by SQLite; `limit` is
    /// clamped to [`MAX_DIRECTORY_PAGE_SIZE`].
    pub fn directory_children_page(
        &self,
        path: &str,
        offset: usize,
        limit: usize,
    ) -> Result<DirectoryPage> {
        let limit = limit.min(MAX_DIRECTORY_PAGE_SIZE);
        let normalized = if path.is_empty() || path == "/" {
            "/".to_string()
        } else {
            normalize_path(path)?
        };
        let key = normalized.to_lowercase();
        let canonical: Option<String> = self
            .connection
            .query_row(
                "SELECT path FROM directories WHERE path_key=?1",
                [&key],
                |row| row.get(0),
            )
            .optional()?;
        let display_dir = canonical.unwrap_or_else(|| normalized.clone());
        let prefix_key = if normalized == "/" {
            "/".to_string()
        } else {
            format!("{key}/")
        };
        let prefix_display = if display_dir == "/" {
            "/".to_string()
        } else {
            format!("{display_dir}/")
        };
        let prefix_upper = prefix_upper_bound(&prefix_key);
        let prefix_like = format!("{}%", escape_like(&prefix_key));
        let key_len = prefix_key.chars().count() as i64;
        let display_len = prefix_display.chars().count() as i64;

        let cte = directory_entries_cte();
        let page_sql = format!(
            "{cte}
             SELECT path, name, kind, size, staging_state, count(*) OVER () AS total
             FROM deduped
             ORDER BY kind COLLATE BINARY ASC,
                      name_key COLLATE BINARY ASC,
                      name COLLATE BINARY ASC,
                      path COLLATE BINARY ASC
             LIMIT :limit OFFSET :offset"
        );
        let mut statement = self.connection.prepare(&page_sql)?;
        let mut items = Vec::new();
        let mut total = 0_u64;
        let rows = statement.query_map(
            named_params! {
                ":prefix_key": &prefix_key,
                ":prefix_upper": &prefix_upper,
                ":prefix_like": &prefix_like,
                ":prefix_display": &prefix_display,
                ":key_len": key_len,
                ":display_len": display_len,
                ":limit": limit as i64,
                ":offset": offset as i64,
            },
            |row| {
                let item = item_from_columns(row, 0, 1, 2, 3, 4)?;
                let total = read_u64(row, 5)?;
                Ok((item, total))
            },
        )?;
        for row in rows {
            let (item, page_total) = row?;
            total = page_total;
            items.push(item);
        }
        // An empty window (zero limit or an offset past the end) returns no
        // window-count row, so fetch the total with a dedicated count query.
        if items.is_empty() {
            let count_sql = format!("{cte} SELECT count(*) FROM deduped");
            let mut count_statement = self.connection.prepare(&count_sql)?;
            total = count_statement.query_row(
                named_params! {
                    ":prefix_key": &prefix_key,
                    ":prefix_upper": &prefix_upper,
                    ":prefix_like": &prefix_like,
                    ":prefix_display": &prefix_display,
                    ":key_len": key_len,
                    ":display_len": display_len,
                },
                |row| read_u64(row, 0),
            )?;
        }
        Ok(DirectoryPage {
            path: display_dir,
            offset: offset as u64,
            limit: limit as u64,
            total,
            items,
        })
    }

    /// Search local filenames case-insensitively and return the first matches.
    ///
    /// Matching is a literal substring of the final path component
    /// (`path_key` basename) over published files plus the staging overlay,
    /// where a staging entry overrides a published file with the same lowercased
    /// path. Directory components are not matched. `%`, `_` and `\` in the query
    /// are escaped. Results are ordered by `path_key` and limited to
    /// [`MAX_FILE_SEARCH_LIMIT`].
    pub fn search_files(&self, query: &str, limit: usize) -> Result<FileSearchResult> {
        let query = query.trim();
        let limit = limit.min(MAX_FILE_SEARCH_LIMIT);
        if query.is_empty() {
            return Ok(FileSearchResult {
                query: String::new(),
                limit: limit as u64,
                total: 0,
                items: Vec::new(),
            });
        }
        let query_lower = query.to_lowercase();
        let pattern = format!("%{}%", escape_like(&query_lower));

        // Phase 1 scans the covering `path_key` indexes with the escaped LIKE
        // pattern, then filters to the basename in Rust so directory-name
        // matches never become false positives. UNION deduplicates files and
        // staging rows sharing one path key.
        let candidate_sql = "SELECT path_key FROM files WHERE path_key LIKE ?1 ESCAPE '\\'
                             UNION
                             SELECT path_key FROM staging_files WHERE path_key LIKE ?1 ESCAPE '\\'
                             ORDER BY path_key";
        let mut total = 0_u64;
        let mut top_keys: Vec<String> = Vec::new();
        {
            let mut statement = self.connection.prepare(candidate_sql)?;
            let mut rows = statement.query(params![pattern])?;
            while let Some(row) = rows.next()? {
                let path_key: String = row.get(0)?;
                let filename = path_key.rsplit('/').next().unwrap_or(&path_key);
                if !filename.contains(&query_lower) {
                    continue;
                }
                total += 1;
                if top_keys.len() < limit {
                    top_keys.push(path_key);
                }
            }
        }

        let mut items = Vec::with_capacity(top_keys.len());
        if !top_keys.is_empty() {
            // Phase 2 reads full metadata only for the matched top window.
            let placeholders: Vec<String> = (1..=top_keys.len())
                .map(|index| format!("?{index}"))
                .collect();
            let list = placeholders.join(",");
            let detail_sql = format!(
                "SELECT path_key, path, size, NULL, 0 FROM files WHERE path_key IN ({list})
                 UNION ALL
                 SELECT path_key, path, size, state, 1 FROM staging_files WHERE path_key IN ({list})"
            );
            let mut details: HashMap<String, (i64, String, u64, Option<StagingState>)> =
                HashMap::with_capacity(top_keys.len());
            {
                let mut statement = self.connection.prepare(&detail_sql)?;
                let mut rows = statement.query(rusqlite::params_from_iter(top_keys.iter()))?;
                while let Some(row) = rows.next()? {
                    let path_key: String = row.get(0)?;
                    let path: String = row.get(1)?;
                    let size = read_u64(row, 2)?;
                    let staging_state = optional_staging_state(row, 3)?;
                    let priority: i64 = row.get(4)?;
                    let replace = details
                        .get(&path_key)
                        .is_none_or(|(current_priority, _, _, _)| priority > *current_priority);
                    if replace {
                        details.insert(path_key, (priority, path, size, staging_state));
                    }
                }
            }
            for key in &top_keys {
                if let Some((_, path, size, staging_state)) = details.remove(key) {
                    let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                    items.push(CatalogueItem {
                        name,
                        path,
                        kind: CatalogueItemKind::File,
                        size: Some(size),
                        staging_state,
                    });
                }
            }
        }

        Ok(FileSearchResult {
            query: query.to_string(),
            limit: limit as u64,
            total,
            items,
        })
    }

    /// Return lightweight catalogue counters and the first `task_limit` tasks.
    ///
    /// This lets the desktop shell keep its counts and transfer drawer current
    /// without transferring the whole catalogue or task table over IPC.
    pub fn catalogue_overview(&self, task_limit: usize) -> Result<CatalogueOverview> {
        let task_limit = task_limit.min(MAX_TASK_PREVIEW);
        let (directories, files, staging, tasks, completed_tasks) = self.connection.query_row(
            "SELECT (SELECT count(*) FROM directories),
                        (SELECT count(*) FROM files),
                        (SELECT count(*) FROM staging_files),
                        (SELECT count(*) FROM tasks),
                        (SELECT count(*) FROM tasks WHERE state='completed')",
            [],
            |row| {
                Ok((
                    read_u64(row, 0)?,
                    read_u64(row, 1)?,
                    read_u64(row, 2)?,
                    read_u64(row, 3)?,
                    read_u64(row, 4)?,
                ))
            },
        )?;
        Ok(CatalogueOverview {
            directories,
            files,
            staging,
            tasks,
            completed_tasks,
            task_items: self.task_list(Some(task_limit))?,
        })
    }

    /// List one page of tasks filtered by state, newest first.
    ///
    /// `limit` is clamped to `1..=200`. `total` counts every task matching the
    /// filter and `counts` spans the whole repository regardless of the filter.
    /// Each item carries its source path, bytes covered by recorded chunks and
    /// the expected chunk count derived from `size` and `chunk_size`.
    pub fn task_page(
        &self,
        filter: TaskStatusFilter,
        offset: usize,
        limit: usize,
    ) -> Result<TaskPage> {
        let limit = limit.clamp(1, MAX_TASK_PAGE_SIZE);
        let offset_index = i64::try_from(offset).unwrap_or(i64::MAX);
        let where_clause = match filter {
            TaskStatusFilter::All => "",
            TaskStatusFilter::Active => " WHERE t.state IN ('queued','uploading')",
            TaskStatusFilter::Paused => " WHERE t.state='paused'",
            TaskStatusFilter::Failed => " WHERE t.state='failed'",
            TaskStatusFilter::Completed => " WHERE t.state='completed'",
            TaskStatusFilter::Cancelled => " WHERE t.state='cancelled'",
        };

        // Page ids first so chunk aggregation only touches rows on this page.
        let page_sql = format!(
            "WITH page AS (
                 SELECT t.id FROM tasks t{where_clause}
                 ORDER BY t.id DESC LIMIT :limit OFFSET :offset
             )
             SELECT t.id,t.path,t.size,t.sha256,t.chunk_size,t.state,t.last_error,
                    count(c.ordinal),t.source,coalesce(sum(c.size),0)
             FROM page p
             JOIN tasks t ON t.id=p.id
             LEFT JOIN chunks c ON c.task_id=t.id
             GROUP BY t.id
             ORDER BY t.id DESC"
        );
        let mut statement = self.connection.prepare(&page_sql)?;
        let rows = statement.query_map(
            named_params! {
                ":limit": limit as i64,
                ":offset": offset_index,
            },
            |row| {
                let task = task_row(row)?;
                let source: String = row.get(8)?;
                let processed_bytes = read_u64(row, 9)?;
                Ok((task, source, processed_bytes))
            },
        )?;
        let mut items = Vec::new();
        for row in rows {
            let (task, source, processed_bytes) = row?;
            let total_chunks = if task.size == 0 {
                0
            } else {
                task.size.div_ceil(u64::from(task.chunk_size))
            };
            items.push(TaskListItem {
                task,
                source,
                processed_bytes,
                total_chunks,
            });
        }

        let total_sql = format!("SELECT count(*) FROM tasks t{where_clause}");
        let total = self
            .connection
            .query_row(&total_sql, [], |row| read_u64(row, 0))?;

        let mut counts = TaskCounts::default();
        let mut count_statement = self
            .connection
            .prepare("SELECT state,count(*) FROM tasks GROUP BY state")?;
        let count_rows = count_statement
            .query_map([], |row| Ok((row.get::<_, String>(0)?, read_u64(row, 1)?)))?;
        for row in count_rows {
            let (state, count) = row?;
            let state = TaskState::parse(&state)
                .map_err(|_| Error::Integrity("unknown task state".into()))?;
            counts.all += count;
            match state {
                TaskState::Queued | TaskState::Uploading => counts.active += count,
                TaskState::Paused => counts.paused += count,
                TaskState::Failed => counts.failed += count,
                TaskState::Completed => counts.completed += count,
                TaskState::Cancelled => counts.cancelled += count,
            }
        }

        Ok(TaskPage {
            items,
            offset: offset as u64,
            limit: limit as u64,
            total,
            counts,
        })
    }

    /// Unified case-insensitive basename search across local files (including
    /// the staging overlay), latest remote versions and imported references.
    ///
    /// LIKE wildcards in `query` are escaped. Remote rows are deduplicated to
    /// one latest version per `path_key`. The returned window is ordered by
    /// `path_key` and then source, while `local_total`, `remote_total` and
    /// `imported_total` always report every scope for the query so scope
    /// selectors can show live counts.
    pub fn global_search(
        &self,
        query: &str,
        scope: GlobalSearchScope,
        offset: usize,
        limit: usize,
    ) -> Result<GlobalSearchPage> {
        let query = query.trim().to_string();
        let limit = limit.min(MAX_GLOBAL_SEARCH_LIMIT);
        if query.is_empty() || limit == 0 {
            return Ok(GlobalSearchPage {
                query,
                scope,
                offset: offset as u64,
                limit: limit as u64,
                total: 0,
                local_total: 0,
                remote_total: 0,
                imported_total: 0,
                items: Vec::new(),
            });
        }
        let lower = query.to_lowercase();
        let pattern = format!("%{}%", escape_like(&lower));
        let basename_matches = |path_key: &str| {
            path_key
                .rsplit('/')
                .next()
                .unwrap_or(path_key)
                .contains(&lower)
        };

        let mut local_keys: Vec<String> = Vec::new();
        {
            let mut statement = self.connection.prepare(
                "SELECT path_key FROM files WHERE path_key LIKE ?1 ESCAPE '\\'
                 UNION
                 SELECT path_key FROM staging_files WHERE path_key LIKE ?1 ESCAPE '\\'
                 ORDER BY path_key",
            )?;
            let rows = statement.query_map([&pattern], |row| row.get::<_, String>(0))?;
            for row in rows {
                let key = row?;
                if basename_matches(&key) {
                    local_keys.push(key);
                }
            }
        }

        let mut remote_keys: Vec<String> = Vec::new();
        {
            let mut statement = self.connection.prepare(
                "SELECT rv.path_key FROM remote_versions rv
                 JOIN (SELECT path_key, MAX(version) AS max_version FROM remote_versions GROUP BY path_key) latest
                   ON latest.path_key=rv.path_key AND latest.max_version=rv.version
                 WHERE rv.path_key LIKE ?1 ESCAPE '\\'
                 ORDER BY rv.path_key",
            )?;
            let rows = statement.query_map([&pattern], |row| row.get::<_, String>(0))?;
            for row in rows {
                let key = row?;
                if basename_matches(&key) {
                    remote_keys.push(key);
                }
            }
        }

        let mut imported_keys: Vec<String> = Vec::new();
        {
            let mut statement = self.connection.prepare(
                "SELECT path_key, original_name FROM imported_files WHERE path_key LIKE ?1 ESCAPE '\\' OR original_name LIKE ?1 ESCAPE '\\' ORDER BY path_key",
            )?;
            let rows = statement.query_map([&pattern], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (key, original_name) = row?;
                if basename_matches(&key) || original_name.to_lowercase().contains(&lower) {
                    imported_keys.push(key);
                }
            }
        }

        let local_total = local_keys.len() as u64;
        let remote_total = remote_keys.len() as u64;
        let imported_total = imported_keys.len() as u64;
        let mut candidates: Vec<CandidateMatch> = Vec::new();
        if matches!(scope, GlobalSearchScope::All | GlobalSearchScope::Local) {
            candidates.extend(local_keys.into_iter().map(|path_key| CandidateMatch {
                source: SearchItemSource::Local,
                path_key,
            }));
        }
        if matches!(scope, GlobalSearchScope::All | GlobalSearchScope::Remote) {
            candidates.extend(remote_keys.into_iter().map(|path_key| CandidateMatch {
                source: SearchItemSource::Remote,
                path_key,
            }));
        }
        if matches!(scope, GlobalSearchScope::All | GlobalSearchScope::Imported) {
            candidates.extend(imported_keys.into_iter().map(|path_key| CandidateMatch {
                source: SearchItemSource::Imported,
                path_key,
            }));
        }
        candidates.sort_by(|left, right| {
            left.path_key
                .cmp(&right.path_key)
                .then(left.source_rank().cmp(&right.source_rank()))
        });

        let total = candidates.len() as u64;
        let start = offset.min(candidates.len());
        let end = start.saturating_add(limit).min(candidates.len());
        let mut items = Vec::with_capacity(end - start);
        for candidate in &candidates[start..end] {
            if let Some(item) =
                self.global_search_item(candidate.source, &candidate.path_key, None)?
            {
                items.push(item);
            }
        }
        Ok(GlobalSearchPage {
            query,
            scope,
            offset: offset as u64,
            limit: limit as u64,
            total,
            local_total,
            remote_total,
            imported_total,
            items,
        })
    }

    /// Record that the user opened, previewed or downloaded a file.
    ///
    /// Stored by case-insensitive path key (latest activity wins) and pruned to
    /// [`MAX_RECENT_STORED`] rows. `source` must be `local` or `remote`.
    pub fn record_recent_file(&mut self, path: &str, source: &str, action: &str) -> Result<()> {
        if !matches!(source, "local" | "remote") {
            return Err(Error::Invalid(
                "recent source must be local or remote".into(),
            ));
        }
        if !matches!(action, "open" | "preview" | "download") {
            return Err(Error::Invalid("invalid recent action".into()));
        }
        let normalized = normalize_path(path)?;
        let key = normalized.to_lowercase();
        self.connection.execute(
            "INSERT INTO recent_files(path_key,source,path,action,last_at) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(path_key) DO UPDATE SET source=excluded.source,path=excluded.path,action=excluded.action,last_at=excluded.last_at",
            params![key, source, normalized, action, now_seconds() as i64],
        )?;
        self.connection.execute(
            "DELETE FROM recent_files WHERE path_key NOT IN (SELECT path_key FROM recent_files ORDER BY last_at DESC, path_key ASC LIMIT ?1)",
            [MAX_RECENT_STORED as i64],
        )?;
        Ok(())
    }

    /// Remove all persisted recent-file activity, returning how many rows were removed.
    pub fn clear_recent_files(&mut self) -> Result<u64> {
        let removed = self.connection.execute("DELETE FROM recent_files", [])?;
        Ok(removed as u64)
    }

    /// One window of recent file activity, omitting entries whose underlying
    /// local file or remote version no longer exists.
    pub fn recent_files_page(&self, offset: usize, limit: usize) -> Result<RecentFilePage> {
        let limit = limit.min(MAX_RECENT_PAGE_SIZE);
        let mut statement = self.connection.prepare(
            "SELECT path_key, source, last_at, action FROM recent_files ORDER BY last_at DESC, path_key ASC",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?;
        let mut live = Vec::new();
        for row in rows {
            let (key, source_raw, last_at, action) = row?;
            let source = match source_raw.as_str() {
                "local" => SearchItemSource::Local,
                "remote" => SearchItemSource::Remote,
                _ => continue,
            };
            let last_at = u64::try_from(last_at).unwrap_or_default();
            if let Some(item) = self.global_search_item(source, &key, Some((last_at, action)))? {
                live.push(item);
            }
        }
        let total = live.len() as u64;
        let start = offset.min(live.len());
        let end = start.saturating_add(limit).min(live.len());
        Ok(RecentFilePage {
            offset: offset as u64,
            limit: limit as u64,
            total,
            items: live[start..end].to_vec(),
        })
    }

    fn global_search_item(
        &self,
        source: SearchItemSource,
        path_key: &str,
        activity: Option<(u64, String)>,
    ) -> Result<Option<GlobalSearchItem>> {
        let (last_at, last_action) = match &activity {
            Some((at, action)) => (Some(*at), Some(action.clone())),
            None => (None, None),
        };
        match source {
            SearchItemSource::Local => {
                let staged = self
                    .connection
                    .query_row(
                        "SELECT path, size, state FROM staging_files WHERE path_key=?1",
                        [path_key],
                        |row| {
                            Ok((
                                row.get::<_, String>(0)?,
                                read_u64(row, 1)?,
                                optional_staging_state(row, 2)?,
                            ))
                        },
                    )
                    .optional()?;
                if let Some((path, size, staging_state)) = staged {
                    let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                    return Ok(Some(GlobalSearchItem {
                        source,
                        name,
                        path,
                        size: Some(size),
                        staging_state,
                        version: None,
                        import_id: None,
                        source_title: None,
                        status: None,
                        timestamp: None,
                        last_at,
                        last_action,
                    }));
                }
                let published = self
                    .connection
                    .query_row(
                        "SELECT path, size FROM files WHERE path_key=?1",
                        [path_key],
                        |row| Ok((row.get::<_, String>(0)?, read_u64(row, 1)?)),
                    )
                    .optional()?;
                Ok(published.map(|(path, size)| {
                    let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                    GlobalSearchItem {
                        source,
                        name,
                        path,
                        size: Some(size),
                        staging_state: None,
                        version: None,
                        import_id: None,
                        source_title: None,
                        status: None,
                        timestamp: None,
                        last_at,
                        last_action,
                    }
                }))
            }
            SearchItemSource::Remote => {
                let remote = self
                    .connection
                    .query_row(
                        "SELECT path, version FROM remote_versions WHERE path_key=?1 ORDER BY version DESC LIMIT 1",
                        [path_key],
                        |row| Ok((row.get::<_, String>(0)?, read_u64(row, 1)?)),
                    )
                    .optional()?;
                Ok(remote.map(|(path, version)| {
                    let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                    GlobalSearchItem {
                        source,
                        name,
                        path,
                        size: None,
                        staging_state: None,
                        version: Some(version),
                        import_id: None,
                        source_title: None,
                        status: None,
                        timestamp: None,
                        last_at,
                        last_action,
                    }
                }))
            }
            SearchItemSource::Imported => {
                let imported = self
                    .connection
                    .query_row(
                        "SELECT id, mapped_path, size, source_title, status, source_date FROM imported_files WHERE path_key=?1",
                        [path_key],
                        |row| {
                            Ok((
                                row.get::<_, i64>(0)?,
                                row.get::<_, String>(1)?,
                                read_u64(row, 2)?,
                                row.get::<_, String>(3)?,
                                row.get::<_, String>(4)?,
                                optional_u64(row, 5)?,
                            ))
                        },
                    )
                    .optional()?;
                Ok(
                    imported.map(|(id, path, size, source_title, status, timestamp)| {
                        let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                        GlobalSearchItem {
                            source,
                            name,
                            path,
                            size: Some(size),
                            staging_state: None,
                            version: None,
                            import_id: Some(id),
                            source_title: Some(source_title),
                            status: Some(status),
                            timestamp,
                            last_at,
                            last_action,
                        }
                    }),
                )
            }
        }
    }
}

impl CandidateMatch {
    fn source_rank(&self) -> u8 {
        match self.source {
            SearchItemSource::Local => 0,
            SearchItemSource::Remote => 1,
            SearchItemSource::Imported => 2,
        }
    }
}
