use super::*;
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};

pub(crate) const FILTERED_EXPORT_FORMAT: &str = "fathomdb-inspector-filtered-export-v1";
pub(crate) const MAX_EXPORT_BYTES: usize = 32 * 1024 * 1024;
pub(crate) const FOOTER_RESERVE: usize = 4096;
pub(crate) const MAX_EXAMINED_ROWS: usize = 100_000;
pub(crate) const MAX_EXPORT_ROWS: usize = 10_000;
pub(crate) const DEFAULT_EXPORT_ROWS: usize = 1_000;
pub(crate) const MAX_EXPORT_HANDLES: usize = 500;
pub(crate) const MAX_BODY_PREVIEW_BYTES: usize = 4096;
pub(crate) const EXPORT_WORK_TIME: std::time::Duration = std::time::Duration::from_secs(25);

const CSV_HEADER: &str = "class,scope,write_cursor,entry_id,revision_id,kind,structural_role,artifact_role,state,logical_id,source_id,collection_name,record_key,superseded,body_bytes,body_truncated,body_preview_state,body_preview\r\n";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ExportFormat {
    Ndjson,
    Json,
    Csv,
}

impl ExportFormat {
    pub(crate) fn parse(raw: &str) -> Result<Self, &'static str> {
        match raw {
            "ndjson" => Ok(Self::Ndjson),
            "json" => Ok(Self::Json),
            "csv" => Ok(Self::Csv),
            _ => Err("invalid_range"),
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Ndjson => "ndjson",
            Self::Json => "json",
            Self::Csv => "csv",
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum FilteredExportSource {
    Browse {
        class: Class,
        #[serde(default)]
        filter: Box<Filter>,
        #[serde(default)]
        after: Option<String>,
    },
    Handles {
        handles: Vec<String>,
    },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FilteredExportRequest {
    pub(crate) destination: String,
    pub(crate) format: String,
    pub(crate) source: FilteredExportSource,
    #[serde(default)]
    pub(crate) include_body_preview: bool,
    #[serde(default)]
    pub(crate) max_rows: Option<usize>,
}

enum FilteredExportPlan {
    Browse {
        class: Class,
        filter: Box<Filter>,
        after: i64,
        parsed_predicates: Vec<fathomdb_engine::PropertyPredicate>,
    },
    Handles {
        locators: Vec<Locator>,
    },
}

pub(crate) struct PreparedFilteredExport {
    pub(crate) destination: PathBuf,
    pub(crate) parent_device: u64,
    pub(crate) parent_inode: u64,
    pub(crate) format: ExportFormat,
    plan: FilteredExportPlan,
    pub(crate) include_body_preview: bool,
    pub(crate) max_rows: usize,
}

#[derive(Serialize)]
struct ExportRow {
    class: Class,
    scope: String,
    write_cursor: String,
    entry_id: Option<String>,
    revision_id: Option<String>,
    kind: Option<String>,
    structural_role: Option<String>,
    artifact_role: Option<String>,
    state: Option<String>,
    logical_id: Option<String>,
    source_id: Option<String>,
    collection_name: Option<String>,
    record_key: Option<String>,
    superseded: Option<bool>,
    body_bytes: Option<u64>,
    body_preview: Option<String>,
    body_preview_state: &'static str,
    body_truncated: bool,
}

fn export_columns(class: Class) -> &'static [&'static str] {
    match class {
        Class::Node => {
            &["kind", "logical_id", "source_id", "scope", "row_kind", "state", "superseded_at"]
        }
        Class::Edge => &["kind", "logical_id", "source_id", "scope", "superseded_at"],
        Class::Current | Class::Log => &["collection_name", "record_key", "scope"],
    }
}

pub(crate) fn format_csv_text_cell(raw: &str, neutralized: &mut bool) -> String {
    let cleaned = raw.replace('\0', "\u{FFFD}");
    let starts_dangerous = cleaned.starts_with(['=', '+', '-', '@', '\t', '\r', '\n']);
    let trimmed_dangerous =
        cleaned.trim_start_matches([' ', '\t', '\r', '\n']).starts_with(['=', '+', '-', '@']);
    let safe = if starts_dangerous || trimmed_dangerous {
        *neutralized = true;
        format!("'{cleaned}")
    } else {
        cleaned
    };
    if safe.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", safe.replace('"', "\"\""))
    } else {
        safe
    }
}

fn format_csv_opt_text(raw: Option<&str>, neutralized: &mut bool) -> String {
    match raw {
        Some(s) => format_csv_text_cell(s, neutralized),
        None => String::new(),
    }
}

fn encode_csv_row(row: &ExportRow, neutralized: &mut bool) -> Vec<u8> {
    let mut fields = Vec::with_capacity(18);
    fields.push(row.class.label().to_string());
    fields.push(format_csv_text_cell(&row.scope, neutralized));
    fields.push(row.write_cursor.clone());
    fields.push(row.entry_id.clone().unwrap_or_default());
    fields.push(format_csv_opt_text(row.revision_id.as_deref(), neutralized));
    fields.push(format_csv_opt_text(row.kind.as_deref(), neutralized));
    fields.push(format_csv_opt_text(row.structural_role.as_deref(), neutralized));
    fields.push(format_csv_opt_text(row.artifact_role.as_deref(), neutralized));
    fields.push(format_csv_opt_text(row.state.as_deref(), neutralized));
    fields.push(format_csv_opt_text(row.logical_id.as_deref(), neutralized));
    fields.push(format_csv_opt_text(row.source_id.as_deref(), neutralized));
    fields.push(format_csv_opt_text(row.collection_name.as_deref(), neutralized));
    fields.push(format_csv_opt_text(row.record_key.as_deref(), neutralized));
    fields.push(match row.superseded {
        Some(true) => "true".to_string(),
        Some(false) => "false".to_string(),
        None => String::new(),
    });
    fields.push(row.body_bytes.map(|n| n.to_string()).unwrap_or_default());
    fields.push(if row.body_truncated { "true".to_string() } else { "false".to_string() });
    fields.push(row.body_preview_state.to_string());
    fields.push(format_csv_opt_text(row.body_preview.as_deref(), neutralized));
    let mut line = fields.join(",");
    line.push_str("\r\n");
    line.into_bytes()
}

fn read_bounded_body_preview(
    c: &crate::session::ReadConnection,
    locator: &Locator,
    include_body_preview: bool,
) -> Result<(Option<String>, &'static str, bool), &'static str> {
    if !include_body_preview {
        return Ok((None, "omitted", false));
    }
    let col =
        crate::window::Column::open(c, locator.class.table(), locator.class.body(), locator.rowid)?;
    let Some(total) = col.len() else {
        return Ok((None, "null", false));
    };
    let bytes = col.read(0, MAX_BODY_PREVIEW_BYTES)?.unwrap_or_default();
    match std::str::from_utf8(&bytes) {
        Ok(s) => Ok((Some(s.to_string()), "ok", bytes.len() < total)),
        Err(err) if err.error_len().is_none() && total > MAX_BODY_PREVIEW_BYTES => {
            let valid = std::str::from_utf8(&bytes[..err.valid_up_to()]).map_err(|_| "storage")?;
            Ok((Some(valid.to_string()), "ok", true))
        }
        Err(_) => Ok((None, "non_utf8", false)),
    }
}

fn build_export_row(
    c: &crate::session::ReadConnection,
    locator: &Locator,
    record: &Value,
    include_body_preview: bool,
) -> Result<ExportRow, &'static str> {
    let body_bytes: Option<u64> = c
        .query_row(
            &format!(
                "SELECT octet_length({}) FROM {} WHERE rowid=?1 AND write_cursor=?2",
                locator.class.body(),
                locator.class.table()
            ),
            params![locator.rowid, locator.cursor],
            |r| r.get::<_, Option<i64>>(0),
        )
        .map_err(|_| "storage")?
        .and_then(|n| u64::try_from(n).ok());

    let superseded: Option<bool> = if locator.class.canonical() {
        Some(
            c.query_row(
                &format!(
                    "SELECT superseded_at IS NOT NULL FROM {} WHERE rowid=?1 AND write_cursor=?2",
                    locator.class.table()
                ),
                params![locator.rowid, locator.cursor],
                |r| r.get(0),
            )
            .map_err(|_| "storage")?,
        )
    } else {
        None
    };

    let (body_preview, body_preview_state, body_truncated) =
        read_bounded_body_preview(c, locator, include_body_preview)?;

    Ok(ExportRow {
        class: locator.class,
        scope: record["scope"].as_str().unwrap_or("").to_string(),
        write_cursor: locator.cursor.to_string(),
        entry_id: if locator.class == Class::Log { Some(locator.rowid.to_string()) } else { None },
        revision_id: record["revision_id"].as_str().map(String::from),
        kind: record["kind"].as_str().map(String::from),
        structural_role: record["structural_role"].as_str().map(String::from),
        artifact_role: record["artifact_role"].as_str().map(String::from),
        state: record["state"].as_str().map(String::from),
        logical_id: record["logical_id"].as_str().map(String::from),
        source_id: record["source_id"].as_str().map(String::from),
        collection_name: record["collection_name"].as_str().map(String::from),
        record_key: record["record_key"].as_str().map(String::from),
        superseded,
        body_bytes,
        body_preview,
        body_preview_state,
        body_truncated,
    })
}

fn format_row_bytes(
    format: ExportFormat,
    row: &ExportRow,
    rows_exported: usize,
    csv_formula_neutralized: &mut bool,
) -> Result<Vec<u8>, &'static str> {
    match format {
        ExportFormat::Ndjson => {
            let mut out = serde_json::to_vec(row).map_err(|_| "storage")?;
            out.push(b'\n');
            Ok(out)
        }
        ExportFormat::Json => {
            let mut out = Vec::new();
            if rows_exported > 0 {
                out.push(b',');
            }
            serde_json::to_writer(&mut out, row).map_err(|_| "storage")?;
            Ok(out)
        }
        ExportFormat::Csv => Ok(encode_csv_row(row, csv_formula_neutralized)),
    }
}

impl Reader {
    pub(crate) fn prepare_filtered_export(
        &mut self,
        request: FilteredExportRequest,
    ) -> Result<PreparedFilteredExport, &'static str> {
        let format = ExportFormat::parse(&request.format)?;
        let requested_max = request.max_rows.unwrap_or(DEFAULT_EXPORT_ROWS);
        if !(1..=MAX_EXPORT_ROWS).contains(&requested_max) {
            return Err("invalid_range");
        }
        let (canon_dest, parent_device, parent_inode) =
            self.validate_path_exclusions(&request.destination)?;
        Self::check_nonexistent_path(Path::new(&request.destination))?;
        Self::check_nonexistent_path(&canon_dest)?;

        let (plan, effective_max_rows) = match request.source {
            FilteredExportSource::Browse { class, filter, after } => {
                let after_i64 = match after {
                    Some(ref s) => s.parse::<i64>().map_err(|_| "invalid_range")?,
                    None => 0,
                };
                if after_i64 < 0 {
                    return Err("invalid_range");
                }
                let parsed_predicates = self.validate_browse_filter(class, &filter)?;
                (
                    FilteredExportPlan::Browse {
                        class,
                        filter,
                        after: after_i64,
                        parsed_predicates,
                    },
                    requested_max,
                )
            }
            FilteredExportSource::Handles { handles } => {
                if handles.is_empty() || handles.len() > MAX_EXPORT_HANDLES {
                    return Err("invalid_range");
                }
                let mut seen: HashSet<(Class, i64)> = HashSet::with_capacity(handles.len());
                let mut locators = Vec::with_capacity(handles.len());
                for handle in &handles {
                    if self.attributes.contains_key(handle) {
                        return Err("unsupported_constraint");
                    }
                    let locator = self.handles.get(handle).cloned().ok_or("reference_expired")?;
                    if seen.insert((locator.class, locator.rowid)) {
                        locators.push(locator);
                    }
                }
                let capped = requested_max.min(locators.len());
                (FilteredExportPlan::Handles { locators }, capped)
            }
        };

        Ok(PreparedFilteredExport {
            destination: canon_dest,
            parent_device,
            parent_inode,
            format,
            plan,
            include_body_preview: request.include_body_preview,
            max_rows: effective_max_rows,
        })
    }

    pub(crate) fn filtered_export_to_sink(
        &mut self,
        prepared: PreparedFilteredExport,
        mut sink: std::fs::File,
    ) -> Result<Value, &'static str> {
        let mut outcome = self.filtered_export_to_writer(
            &prepared,
            &mut sink,
            MAX_EXPORT_BYTES,
            FOOTER_RESERVE,
            || false,
        )?;
        if matches!(outcome["status"].as_str(), Some("complete" | "partial"))
            && outcome["error"].is_null()
            && sink.sync_all().is_err()
        {
            outcome["status"] = json!("partial");
            outcome["error"] = json!("export_failed");
        }
        Ok(outcome)
    }

    #[cfg(test)]
    pub(crate) fn filtered_export_direct(
        &mut self,
        request: FilteredExportRequest,
    ) -> Result<Value, &'static str> {
        use std::os::unix::fs::OpenOptionsExt;
        let prepared = self.prepare_filtered_export(request)?;
        let sink = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&prepared.destination)
            .map_err(|_| "destination_unavailable")?;
        self.filtered_export_to_sink(prepared, sink)
    }

    pub(crate) fn filtered_export_to_writer<W: Write>(
        &mut self,
        prepared: &PreparedFilteredExport,
        writer: &mut W,
        max_bytes: usize,
        footer_reserve: usize,
        mut cancel: impl FnMut() -> bool,
    ) -> Result<Value, &'static str> {
        let deadline = std::time::Instant::now() + EXPORT_WORK_TIME;
        let policy = self.session.policy;
        let mode_str = match &prepared.plan {
            FilteredExportPlan::Browse { .. } => "browse",
            FilteredExportPlan::Handles { .. } => "handles",
        };

        // Pre-scan checks before writing any byte to the file so pre-scan failures leave 0 bytes.
        if cancel() {
            return Ok(json!({
                "status": "cancelled",
                "error": "cancelled",
                "path": prepared.destination,
                "format": prepared.format.as_str(),
                "export_format": FILTERED_EXPORT_FORMAT,
                "mode": mode_str,
                "rows_exported": 0,
                "withheld_rows": 0,
                "examined_rows": 0,
                "bytes_written": "0",
                "truncated": true,
                "truncation_reason": "cancelled",
                "csv_formula_neutralized": false,
                "include_body_preview": prepared.include_body_preview,
            }));
        }

        let initial_conn = self.session.connection()?;
        let initial_context = self.context(&initial_conn)?;
        let initial_context_json = initial_context.clone();

        let preamble: Vec<u8> = match prepared.format {
            ExportFormat::Ndjson => Vec::new(),
            ExportFormat::Json => {
                let mut prefix = serde_json::to_vec(&json!({
                    "format": FILTERED_EXPORT_FORMAT,
                    "database_id": self.session.database_id,
                    "schema_version": fathomdb_schema::SCHEMA_VERSION,
                    "mode": mode_str,
                    "policy": policy,
                    "context": initial_context_json,
                }))
                .map_err(|_| "storage")?;
                // Replace trailing '}' with ',"items":[' to stream JSON cleanly.
                if prefix.pop() != Some(b'}') {
                    return Err("storage");
                }
                prefix.extend_from_slice(b",\"items\":[");
                prefix
            }
            ExportFormat::Csv => CSV_HEADER.as_bytes().to_vec(),
        };

        let worst_summary = json!({
            "status": "partial",
            "rows_exported": usize::MAX,
            "withheld_rows": usize::MAX,
            "examined_rows": usize::MAX,
            "truncated": true,
            "truncation_reason": "examined_row_cap",
            "csv_formula_neutralized": true,
            "policy": policy,
            "database_id": self.session.database_id,
            "schema_version": fathomdb_schema::SCHEMA_VERSION,
        });
        let worst_closing_len: usize = match prepared.format {
            ExportFormat::Ndjson => {
                serde_json::to_vec(&json!({"_export_footer": worst_summary}))
                    .map_err(|_| "storage")?
                    .len()
                    + 1
            }
            ExportFormat::Json => {
                b"],\"summary\":".len()
                    + serde_json::to_vec(&worst_summary).map_err(|_| "storage")?.len()
                    + 2
            }
            ExportFormat::Csv => 0,
        };
        let effective_reserve = footer_reserve.max(worst_closing_len);
        if preamble.len().saturating_add(effective_reserve) > max_bytes {
            return Err("budget_exhausted");
        }

        let mut bytes_written: usize = 0;
        let mut rows_exported: usize = 0;
        let mut withheld_rows: usize = 0;
        let mut examined_rows: usize = 0;
        let mut truncated = false;
        let mut truncation_reason: Option<&'static str> = None;
        let mut csv_formula_neutralized = false;
        let mut cancelled = false;
        let mut write_failed = false;

        if cancel() {
            return Ok(json!({
                "status": "cancelled",
                "error": "cancelled",
                "path": prepared.destination,
                "format": prepared.format.as_str(),
                "export_format": FILTERED_EXPORT_FORMAT,
                "mode": mode_str,
                "rows_exported": 0,
                "withheld_rows": 0,
                "examined_rows": 0,
                "bytes_written": "0",
                "truncated": true,
                "truncation_reason": "cancelled",
                "csv_formula_neutralized": false,
                "include_body_preview": prepared.include_body_preview,
                "context": Self::finished(initial_context),
            }));
        }

        if !preamble.is_empty() {
            if writer.write_all(&preamble).is_err() {
                return Err("export_failed");
            }
            bytes_written += preamble.len();
        }

        match &prepared.plan {
            FilteredExportPlan::Browse { class, filter, after, parsed_predicates } => {
                let class = *class;
                let c = initial_conn;
                let (browse_sql, browse_params) = browse_query_for_plan(class, *after, filter);
                let mut statement = c.prepare(&browse_sql).map_err(|_| "storage")?;
                let mut rows = statement
                    .query(rusqlite::params_from_iter(browse_params.iter()))
                    .map_err(|_| "storage")?;
                let mut attribute_examined = 0usize;

                loop {
                    let row = match rows.next() {
                        Ok(Some(r)) => r,
                        Ok(None) => break,
                        Err(err) => {
                            truncated = true;
                            truncation_reason = if err.sqlite_error_code()
                                == Some(rusqlite::ErrorCode::OperationInterrupted)
                            {
                                Some("work_deadline")
                            } else {
                                Some("storage_error")
                            };
                            break;
                        }
                    };
                    if cancel() {
                        cancelled = true;
                        break;
                    }
                    if std::time::Instant::now() >= deadline {
                        truncated = true;
                        truncation_reason = Some("work_deadline");
                        break;
                    }
                    if examined_rows >= MAX_EXAMINED_ROWS {
                        truncated = true;
                        truncation_reason = Some("examined_row_cap");
                        break;
                    }
                    examined_rows += 1;

                    let rowid: i64 = row.get(0).map_err(|_| "storage")?;
                    let cursor: i64 = row.get(1).map_err(|_| "storage")?;
                    let row_scope: String = row.get(2).map_err(|_| "storage")?;
                    let revision_rowid = if class.canonical() {
                        c.prepare_cached(
                            "SELECT rowid FROM _fathomdb_artifact_revisions \
                             WHERE scope=?1 AND artifact_class=?2 AND write_cursor=?3",
                        )
                        .map_err(|_| "storage")?
                        .query_row(params![&row_scope, class.label(), cursor], |r| r.get(0))
                        .optional()
                        .map_err(|_| "storage")?
                    } else {
                        None
                    };
                    let locator = Locator { class, rowid, cursor, revision_rowid };
                    let (record, classification) =
                        match Self::summary_fields(&c, &locator, export_columns(class)) {
                            Ok(pair) => pair,
                            Err("unavailable" | "reference_expired" | "unknown_classification") => {
                                withheld_rows += 1;
                                continue;
                            }
                            Err("budget_exhausted") => {
                                truncated = true;
                                truncation_reason = Some("work_deadline");
                                break;
                            }
                            Err(other) => return Err(other),
                        };
                    // Enforce D-01 strictly before evaluating user filters or emitting.
                    if !policy.permits(classification) {
                        withheld_rows += 1;
                        continue;
                    }
                    if let Some(ref target_state) = filter.state {
                        if record["state"].as_str() != Some(target_state.as_str()) {
                            continue;
                        }
                    }
                    let matching = if class.canonical() {
                        c.query_row(
                            &format!(
                                "SELECT CASE WHEN ?2 IS NULL THEN 1 WHEN octet_length(kind)!=octet_length(?2) THEN 0 ELSE COALESCE(kind=?2,0) END \
                                 AND CASE WHEN ?3 IS NULL THEN 1 WHEN octet_length({role})!=octet_length(?3) THEN 0 ELSE COALESCE({role}=?3,0) END \
                                 AND CASE WHEN ?4 IS NULL THEN 1 WHEN octet_length(source_id)!=octet_length(?4) THEN 0 ELSE COALESCE(source_id=?4,0) END \
                                 AND CASE WHEN ?5 IS NULL THEN 1 WHEN octet_length(logical_id)!=octet_length(?5) THEN 0 ELSE COALESCE(logical_id=?5,0) END \
                                 FROM {} WHERE rowid=?1",
                                class.table(),
                                role = if class == Class::Node { "row_kind" } else { "NULL" }
                            ),
                            params![rowid, filter.kind, filter.role, filter.source, filter.identity],
                            |r| r.get::<_, bool>(0),
                        )
                    } else {
                        c.query_row(
                            &format!(
                                "SELECT CASE WHEN ?2 IS NULL THEN 1 WHEN octet_length(collection_name)!=octet_length(?2) THEN 0 ELSE COALESCE(collection_name=?2,0) END \
                                 AND CASE WHEN ?3 IS NULL THEN 1 WHEN octet_length(record_key)!=octet_length(?3) THEN 0 ELSE COALESCE(record_key=?3,0) END \
                                 FROM {} WHERE rowid=?1",
                                class.table()
                            ),
                            params![rowid, filter.collection, filter.identity],
                            |r| r.get::<_, bool>(0),
                        )
                    }
                    .map_err(|_| "storage")?;
                    if !matching {
                        continue;
                    }
                    if let Some(ref name) = filter.attribute {
                        match Self::attribute_matches(
                            &c,
                            cursor,
                            name,
                            &mut examined_rows,
                            &mut attribute_examined,
                        ) {
                            Ok(true) => {}
                            Ok(false) => continue,
                            Err("budget_exhausted") => {
                                truncated = true;
                                truncation_reason = Some("examined_row_cap");
                                break;
                            }
                            Err(other) => return Err(other),
                        }
                    }
                    if !parsed_predicates.is_empty() {
                        match Self::property_predicates_match(
                            &c,
                            class,
                            cursor,
                            parsed_predicates,
                            deadline,
                            &mut examined_rows,
                        ) {
                            Ok(true) => {}
                            Ok(false) => continue,
                            Err("budget_exhausted") => {
                                truncated = true;
                                truncation_reason = if std::time::Instant::now() >= deadline {
                                    Some("work_deadline")
                                } else {
                                    Some("examined_row_cap")
                                };
                                break;
                            }
                            Err(other) => return Err(other),
                        }
                    }
                    if rows_exported >= prepared.max_rows {
                        truncated = true;
                        truncation_reason = Some("max_rows_cap");
                        break;
                    }

                    let export_row =
                        build_export_row(&c, &locator, &record, prepared.include_body_preview)?;
                    let mut row_neutralized = csv_formula_neutralized;
                    let row_bytes = format_row_bytes(
                        prepared.format,
                        &export_row,
                        rows_exported,
                        &mut row_neutralized,
                    )?;
                    if bytes_written
                        .saturating_add(row_bytes.len())
                        .saturating_add(effective_reserve)
                        > max_bytes
                    {
                        truncated = true;
                        truncation_reason = Some("export_byte_cap");
                        break;
                    }
                    if writer.write_all(&row_bytes).is_err() {
                        write_failed = true;
                        break;
                    }
                    bytes_written += row_bytes.len();
                    rows_exported += 1;
                    csv_formula_neutralized = row_neutralized;
                }
            }
            FilteredExportPlan::Handles { locators } => {
                drop(initial_conn);
                for locator in locators {
                    if cancel() {
                        cancelled = true;
                        break;
                    }
                    if std::time::Instant::now() >= deadline {
                        truncated = true;
                        truncation_reason = Some("work_deadline");
                        break;
                    }
                    examined_rows += 1;
                    // Re-open a fresh ReadConnection per handle so mid-export erasures/transitions are caught.
                    let c = self.session.connection()?;
                    let (record, classification) =
                        match Self::summary_fields(&c, locator, export_columns(locator.class)) {
                            Ok(pair) => pair,
                            Err("unavailable" | "reference_expired" | "unknown_classification") => {
                                withheld_rows += 1;
                                continue;
                            }
                            Err("budget_exhausted") => {
                                truncated = true;
                                truncation_reason = Some("work_deadline");
                                break;
                            }
                            Err(other) => return Err(other),
                        };
                    if !policy.permits(classification) {
                        withheld_rows += 1;
                        continue;
                    }
                    if rows_exported >= prepared.max_rows {
                        truncated = true;
                        truncation_reason = Some("max_rows_cap");
                        break;
                    }
                    let export_row =
                        build_export_row(&c, locator, &record, prepared.include_body_preview)?;
                    let mut row_neutralized = csv_formula_neutralized;
                    let row_bytes = format_row_bytes(
                        prepared.format,
                        &export_row,
                        rows_exported,
                        &mut row_neutralized,
                    )?;
                    if bytes_written
                        .saturating_add(row_bytes.len())
                        .saturating_add(effective_reserve)
                        > max_bytes
                    {
                        truncated = true;
                        truncation_reason = Some("export_byte_cap");
                        break;
                    }
                    if writer.write_all(&row_bytes).is_err() {
                        write_failed = true;
                        break;
                    }
                    bytes_written += row_bytes.len();
                    rows_exported += 1;
                    csv_formula_neutralized = row_neutralized;
                }
            }
        }

        let finished_context = Self::finished(initial_context);

        if cancelled {
            return Ok(json!({
                "status": "cancelled",
                "error": "cancelled",
                "path": prepared.destination,
                "format": prepared.format.as_str(),
                "export_format": FILTERED_EXPORT_FORMAT,
                "mode": mode_str,
                "rows_exported": rows_exported,
                "withheld_rows": withheld_rows,
                "examined_rows": examined_rows,
                "bytes_written": bytes_written.to_string(),
                "truncated": true,
                "truncation_reason": "cancelled",
                "csv_formula_neutralized": csv_formula_neutralized,
                "include_body_preview": prepared.include_body_preview,
                "context": finished_context,
            }));
        }

        if write_failed {
            if bytes_written == 0 {
                return Err("export_failed");
            }
            return Ok(json!({
                "status": "partial",
                "error": "export_failed",
                "path": prepared.destination,
                "format": prepared.format.as_str(),
                "export_format": FILTERED_EXPORT_FORMAT,
                "mode": mode_str,
                "rows_exported": rows_exported,
                "withheld_rows": withheld_rows,
                "examined_rows": examined_rows,
                "bytes_written": bytes_written.to_string(),
                "truncated": true,
                "truncation_reason": "write_failed",
                "csv_formula_neutralized": csv_formula_neutralized,
                "include_body_preview": prepared.include_body_preview,
                "context": finished_context,
            }));
        }

        let final_status = if truncated { "partial" } else { "complete" };
        let summary = json!({
            "status": final_status,
            "rows_exported": rows_exported,
            "withheld_rows": withheld_rows,
            "examined_rows": examined_rows,
            "truncated": truncated,
            "truncation_reason": truncation_reason,
            "csv_formula_neutralized": csv_formula_neutralized,
            "policy": policy,
            "database_id": self.session.database_id,
            "schema_version": fathomdb_schema::SCHEMA_VERSION,
        });

        let closing: Vec<u8> = match prepared.format {
            ExportFormat::Ndjson => {
                let mut buf = serde_json::to_vec(&json!({"_export_footer": summary}))
                    .map_err(|_| "storage")?;
                buf.push(b'\n');
                buf
            }
            ExportFormat::Json => {
                let mut buf = b"],\"summary\":".to_vec();
                serde_json::to_writer(&mut buf, &summary).map_err(|_| "storage")?;
                buf.extend_from_slice(b"}\n");
                buf
            }
            ExportFormat::Csv => Vec::new(),
        };

        if bytes_written.saturating_add(closing.len()) > max_bytes {
            return Err("budget_exhausted");
        }
        if !closing.is_empty() && writer.write_all(&closing).is_err() {
            if bytes_written == 0 {
                return Err("export_failed");
            }
            return Ok(json!({
                "status": "partial",
                "error": "export_failed",
                "path": prepared.destination,
                "format": prepared.format.as_str(),
                "export_format": FILTERED_EXPORT_FORMAT,
                "mode": mode_str,
                "rows_exported": rows_exported,
                "withheld_rows": withheld_rows,
                "examined_rows": examined_rows,
                "bytes_written": bytes_written.to_string(),
                "truncated": true,
                "truncation_reason": "write_failed",
                "csv_formula_neutralized": csv_formula_neutralized,
                "include_body_preview": prepared.include_body_preview,
                "context": finished_context,
            }));
        }
        bytes_written += closing.len();
        if writer.flush().is_err() {
            if bytes_written == 0 {
                return Err("export_failed");
            }
            return Ok(json!({
                "status": "partial",
                "error": "export_failed",
                "path": prepared.destination,
                "format": prepared.format.as_str(),
                "export_format": FILTERED_EXPORT_FORMAT,
                "mode": mode_str,
                "rows_exported": rows_exported,
                "withheld_rows": withheld_rows,
                "examined_rows": examined_rows,
                "bytes_written": bytes_written.to_string(),
                "truncated": true,
                "truncation_reason": "write_failed",
                "csv_formula_neutralized": csv_formula_neutralized,
                "include_body_preview": prepared.include_body_preview,
                "context": finished_context,
            }));
        }

        Ok(json!({
            "status": final_status,
            "error": Value::Null,
            "path": prepared.destination,
            "format": prepared.format.as_str(),
            "export_format": FILTERED_EXPORT_FORMAT,
            "mode": mode_str,
            "rows_exported": rows_exported,
            "withheld_rows": withheld_rows,
            "examined_rows": examined_rows,
            "bytes_written": bytes_written.to_string(),
            "truncated": truncated,
            "truncation_reason": truncation_reason,
            "csv_formula_neutralized": csv_formula_neutralized,
            "include_body_preview": prepared.include_body_preview,
            "context": finished_context,
            "scope": {
                "policy": policy,
                "max_export_bytes": max_bytes,
                "max_rows": prepared.max_rows,
                "max_examined_rows": MAX_EXAMINED_ROWS,
                "work_deadline_millis": EXPORT_WORK_TIME.as_millis(),
            },
        }))
    }
}
