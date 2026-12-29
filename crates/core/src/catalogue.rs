//! Paginated local catalogue listing, filename search and lightweight overview.
//!
//! These queries run inside SQLite so the desktop WebView can render one
//! directory page without loading or sorting the whole repository catalogue.

use std::collections::HashMap;

use super::*;
use rusqlite::named_params;
use serde::Serialize;

/// Largest directory page accepted by [`Engine::directory_children_page`].
pub const MAX_DIRECTORY_PAGE_SIZE: usize = 1000;
/// Largest search result window accepted by [`Engine::search_files`].
pub const MAX_FILE_SEARCH_LIMIT: usize = 500;
/// Largest task preview accepted by [`Engine::catalogue_overview`].
pub const MAX_TASK_PREVIEW: usize = 100;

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
}
