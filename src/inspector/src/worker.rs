use crate::{
    policy::Policy,
    process::{inherited_socket, receive, send, BUILD},
    session::Session,
    storage::{Class, Filter, Reader},
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Initial {
    path: String,
    model_cache: Option<String>,
    model_view: Option<String>,
    policy: Policy,
    build: String,
    protocol: u32,
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Catalog {
        #[serde(default)]
        scope: Option<String>,
    },
    Check {
        handle: Option<String>,
        #[serde(default)]
        handles: Vec<String>,
        #[serde(default)]
        metadata_handles: Vec<String>,
    },
    Page {
        class: Class,
        after: String,
        limit: usize,
        filter: Filter,
    },
    Sample {
        class: Class,
        after: String,
        filter: Filter,
    },
    Detail {
        handle: String,
        field: Option<String>,
    },
    Chunk {
        handle: String,
        field: String,
        offset: String,
        limit: usize,
    },
    Tree {
        handle: String,
        #[serde(default)]
        field: Option<String>,
        start: String,
        after: Option<String>,
    },
    GraphServing {
        handle: String,
        direction: crate::storage::graph::Direction,
        kind: Option<String>,
        depth: usize,
        #[serde(default)]
        as_of_write_cursor: Option<String>,
        #[serde(default)]
        as_of_epoch_ms: Option<String>,
        #[serde(default)]
        edge_predicates: Vec<crate::storage::predicates::PredicateWire>,
        #[serde(default)]
        target_predicates: Vec<crate::storage::predicates::PredicateWire>,
        #[serde(default)]
        cursor: Option<String>,
        #[serde(default)]
        result_limit: Option<usize>,
    },
    Investigate {
        handle: String,
        #[serde(default)]
        section: Option<String>,
        #[serde(default)]
        derived_after: Option<String>,
        #[serde(default)]
        dependents_after: Option<String>,
    },
    Graph {
        handle: String,
        direction: crate::storage::graph::Direction,
        kind: Option<String>,
        depth: usize,
        expanded: Vec<String>,
        #[serde(default)]
        as_of_write_cursor: Option<String>,
        #[serde(default)]
        as_of_epoch_ms: Option<String>,
    },
    Associations {
        handle: String,
        #[serde(default)]
        derived_after: Option<String>,
        #[serde(default)]
        derived_limit: Option<usize>,
    },
    ActuationReceipts {
        #[serde(default)]
        after: Option<String>,
        #[serde(default)]
        limit: Option<usize>,
        #[serde(default)]
        scope: Option<String>,
        #[serde(default)]
        outcome: Option<String>,
    },
    IntegrityCheck {
        #[serde(default)]
        full: bool,
        #[serde(default)]
        scope: Option<String>,
    },
    DataPlaneIntegrity {
        #[serde(default)]
        checks: Option<Vec<String>>,
        #[serde(default)]
        max_work_units: Option<u32>,
        #[serde(default)]
        max_findings: Option<u32>,
        #[serde(default)]
        cursor: Option<String>,
        #[serde(default)]
        scope: Option<String>,
    },
    Distributions {
        class: Class,
        #[serde(default)]
        scope: Option<String>,
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        property_key: Option<String>,
        #[serde(default)]
        max_rows: Option<usize>,
    },
    VectorStageCompare {
        handle: String,
        vector_rowid: String,
        #[serde(default)]
        limit: Option<usize>,
        #[serde(default)]
        shortlist_k: Option<usize>,
        #[serde(default)]
        include_projection: bool,
    },
    LexicalStoredHistory {
        table: String,
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        scope: Option<String>,
        #[serde(default)]
        lifecycle: Option<String>,
        #[serde(default)]
        after: Option<String>,
        #[serde(default)]
        limit: Option<usize>,
    },
    Lexical {
        route: crate::storage::lexical::Route,
        query: String,
        property: Option<String>,
        #[serde(default)]
        filter: crate::storage::lexical::LexicalFilter,
        #[serde(default)]
        view: crate::storage::lexical::LexicalView,
        #[serde(default)]
        scope: Option<String>,
        limit: usize,
        #[serde(default)]
        collapse: Option<crate::storage::lexical::CollapseWire>,
    },
    Neighborhood {
        handle: String,
        vector_rowid: String,
        after: String,
        limit: usize,
    },
    Serving {
        query: String,
        limit: usize,
        #[serde(default)]
        scope: Option<String>,
        #[serde(default)]
        property_predicates: Vec<crate::storage::predicates::PredicateWire>,
        #[serde(default)]
        use_graph_arm: bool,
        #[serde(default)]
        filter: crate::storage::lexical::LexicalFilter,
        #[serde(default)]
        view: crate::storage::lexical::LexicalView,
        #[serde(default)]
        collapse: Option<crate::storage::lexical::CollapseWire>,
        #[serde(default)]
        graph_options: Option<crate::storage::vector::GraphArmWire>,
        #[serde(default)]
        include_snippets: bool,
        #[serde(default)]
        include_hints: bool,
    },
    Metrics {
        #[serde(default)]
        scope: Option<String>,
    },
    Vectors {
        handle: String,
    },
    Indexed {
        handle: String,
        key: Option<String>,
        offset: String,
        limit: usize,
    },
    Export {
        handle: String,
        destination: String,
    },
    WorkspaceValidate {
        workspace: Value,
    },
    #[cfg(test)]
    WorkspaceSave {
        destination: String,
        #[serde(default)]
        saved_queries: Value,
        #[serde(default)]
        bookmarks: Value,
    },
    #[cfg(test)]
    FilteredExport {
        destination: String,
        format: String,
        source: crate::storage::filtered_export::FilteredExportSource,
        #[serde(default)]
        include_body_preview: bool,
        #[serde(default)]
        max_rows: Option<usize>,
    },
    Close {},
}
#[derive(Deserialize)]
#[serde(tag = "origin", rename_all = "snake_case", deny_unknown_fields)]
enum Message {
    PrepareExport {
        handle: String,
        destination: String,
    },
    ExportSink {
        nonce: String,
    },
    PrepareWorkspaceSave {
        destination: String,
        saved_queries: Value,
        bookmarks: Value,
    },
    WorkspaceSaveSink {
        nonce: String,
    },
    PrepareWorkspaceLoad {
        path: String,
    },
    ValidateWorkspace {
        workspace: Value,
    },
    PrepareFilteredExport {
        request: Value,
    },
    FilteredExportSink {
        nonce: String,
    },
    PrepareDatabaseBackup {
        destination: String,
    },
    PrepareDatabaseExport {
        destination: String,
        format: String,
        #[serde(default)]
        include_vectors: bool,
        #[serde(default)]
        include_audit: bool,
    },
    ResumeEngine {},
    Read {
        request: Value,
    },
    #[cfg(feature = "fixture-control")]
    Fixture {
        control: FixtureControl,
    },
}
#[cfg(feature = "fixture-control")]
#[derive(Deserialize)]
#[serde(tag = "control", rename_all = "snake_case", deny_unknown_fields)]
enum FixtureControl {
    Transition { identity: String, deleted: bool },
    PauseNext { milliseconds: u64 },
}
#[cfg(feature = "fixture-control")]
fn fixture(
    reader: &mut Reader,
    pause: &mut Option<std::time::Duration>,
    control: FixtureControl,
) -> Result<Value, &'static str> {
    match control {
        FixtureControl::PauseNext { milliseconds } => {
            if milliseconds == 0 || milliseconds > 30000 {
                return Err("invalid_range");
            }
            *pause = Some(std::time::Duration::from_millis(milliseconds));
            return Ok(json!({"status":"complete","effects":"fixture_one_shot_owned_pause_armed"}));
        }
        FixtureControl::Transition { identity, deleted } => {
            if identity.is_empty() || identity.len() > 65536 {
                return Err("invalid_range");
            }
            let writer = fathomdb_engine::Engine::open_with_choice(
                &reader.session.path,
                fathomdb_engine::EmbedderChoice::None,
            )
            .map_err(|_| "fixture_failed")?;
            let result = writer
                .engine
                .transition(
                    &identity,
                    if deleted {
                        fathomdb_engine::LifecycleState::Deleted
                    } else {
                        fathomdb_engine::LifecycleState::Active
                    },
                    None,
                )
                .map_err(|_| "fixture_failed");
            let close_result = writer.engine.close().map_err(|_| "fixture_failed");
            result?;
            close_result?;
        }
    }
    Ok(json!({"status":"complete","effects":"fixture_coexisting_writer_transition"}))
}
#[cfg(test)]
pub(crate) fn dispatch(reader: &mut Reader, value: Value) -> Result<Value, &'static str> {
    dispatch_result(reader, value).map_err(|f| f.error)
}
pub(crate) fn dispatch_result(
    reader: &mut Reader,
    value: Value,
) -> Result<Value, crate::failure::Failure> {
    let request: Request = serde_json::from_value(value)
        .map_err(|_| crate::failure::Failure::read("unsupported_operation"))?;
    match request {
        Request::Catalog { scope } => {
            reader.catalog_scoped(scope.as_deref()).map_err(crate::failure::Failure::read)
        }
        Request::Check { handle, handles, metadata_handles } => reader
            .check_many(handle.as_deref(), &handles, &metadata_handles)
            .map_err(crate::failure::Failure::read),
        Request::Page { class, after, limit, filter } => reader
            .page(
                class,
                after.parse().map_err(|_| crate::failure::Failure::read("invalid_range"))?,
                limit,
                filter,
            )
            .map_err(crate::failure::Failure::read),
        Request::Sample { class, after, filter } => reader
            .sample(
                class,
                after.parse().map_err(|_| crate::failure::Failure::read("invalid_range"))?,
                filter,
            )
            .map_err(crate::failure::Failure::read),
        Request::Detail { handle, field } => match field {
            Some(field) => reader.detail_field(&handle, &field),
            None => reader.detail(&handle),
        }
        .map_err(crate::failure::Failure::read),
        Request::Chunk { handle, field, offset, limit } => reader
            .chunk(
                &handle,
                &field,
                offset.parse().map_err(|_| crate::failure::Failure::read("invalid_range"))?,
                limit,
            )
            .map_err(crate::failure::Failure::read),
        Request::Tree { handle, field, start, after } => reader
            .tree_field(
                &handle,
                field.as_deref(),
                start.parse().map_err(|_| crate::failure::Failure::read("invalid_range"))?,
                after
                    .map(|v| v.parse().map_err(|_| crate::failure::Failure::read("invalid_range")))
                    .transpose()?,
            )
            .map_err(crate::failure::Failure::read),
        Request::GraphServing {
            handle,
            direction,
            kind,
            depth,
            as_of_write_cursor,
            as_of_epoch_ms,
            edge_predicates,
            target_predicates,
            cursor,
            result_limit,
        } => {
            let as_of = crate::storage::graph::AsOf::parse(
                as_of_write_cursor.as_deref(),
                as_of_epoch_ms.as_deref(),
            )
            .map_err(crate::failure::Failure::read)?;
            reader
                .graph_serving_with_options(
                    &handle,
                    direction,
                    kind,
                    depth,
                    as_of,
                    &edge_predicates,
                    &target_predicates,
                    cursor.as_deref(),
                    result_limit,
                )
                .map_err(crate::failure::Failure::read)
        }
        Request::Investigate { handle, section, derived_after, dependents_after } => reader
            .investigate_with_options(
                &handle,
                section.as_deref(),
                derived_after.as_deref(),
                dependents_after.as_deref(),
            )
            .map_err(crate::failure::Failure::read),
        Request::Graph {
            handle,
            direction,
            kind,
            depth,
            expanded,
            as_of_write_cursor,
            as_of_epoch_ms,
        } => {
            let as_of = crate::storage::graph::AsOf::parse(
                as_of_write_cursor.as_deref(),
                as_of_epoch_ms.as_deref(),
            )
            .map_err(crate::failure::Failure::read)?;
            reader
                .graph_as_of(&handle, direction, kind, depth, expanded, as_of)
                .map_err(crate::failure::Failure::read)
        }
        Request::Associations { handle, derived_after, derived_limit } => reader
            .associations_with_options(&handle, derived_after.as_deref(), derived_limit)
            .map_err(crate::failure::Failure::read),
        Request::ActuationReceipts { after, limit, scope, outcome } => reader
            .actuation_receipts(after.as_deref(), limit, scope.as_deref(), outcome.as_deref())
            .map_err(crate::failure::Failure::read),
        Request::IntegrityCheck { full, scope } => {
            reader.integrity_check(full, scope.as_deref()).map_err(crate::failure::Failure::read)
        }
        Request::DataPlaneIntegrity { checks, max_work_units, max_findings, cursor, scope } => {
            reader
                .data_plane_integrity(
                    checks,
                    max_work_units,
                    max_findings,
                    cursor.as_deref(),
                    scope.as_deref(),
                )
                .map_err(crate::failure::Failure::read)
        }
        Request::Distributions { class, scope, kind, property_key, max_rows } => reader
            .distributions(
                class,
                scope.as_deref(),
                kind.as_deref(),
                property_key.as_deref(),
                max_rows,
            )
            .map_err(crate::failure::Failure::read),
        Request::VectorStageCompare {
            handle,
            vector_rowid,
            limit,
            shortlist_k,
            include_projection,
        } => reader
            .vector_stage_compare(
                &handle,
                vector_rowid.parse().map_err(|_| crate::failure::Failure::read("invalid_range"))?,
                limit,
                shortlist_k,
                include_projection,
            )
            .map_err(crate::failure::Failure::read),
        Request::LexicalStoredHistory { table, query, scope, lifecycle, after, limit } => {
            let after_val = match after {
                Some(ref s) => {
                    s.parse::<i64>().map_err(|_| crate::failure::Failure::read("invalid_range"))?
                }
                None => 0,
            };
            reader
                .lexical_stored_history(
                    &table,
                    query.as_deref(),
                    scope.as_deref(),
                    lifecycle.as_deref(),
                    after_val,
                    limit,
                )
                .map_err(crate::failure::Failure::read)
        }
        Request::Lexical { route, query, property, filter, view, scope, limit, collapse } => reader
            .lexical_result_with_collapse(
                crate::storage::lexical::Query {
                    route,
                    query,
                    property,
                    filter,
                    view,
                    scope,
                    limit,
                },
                collapse,
            ),
        Request::Neighborhood { handle, vector_rowid, after, limit } => reader
            .neighborhood(
                &handle,
                vector_rowid.parse().map_err(|_| crate::failure::Failure::read("invalid_range"))?,
                after.parse().map_err(|_| crate::failure::Failure::read("invalid_range"))?,
                limit,
            )
            .map_err(crate::failure::Failure::read),
        Request::Serving {
            query,
            limit,
            scope,
            property_predicates,
            use_graph_arm,
            filter,
            view,
            collapse,
            graph_options,
            include_snippets,
            include_hints,
        } => reader.serving_result(crate::storage::vector::ServingOptions {
            query: &query,
            limit,
            scope: scope.as_deref(),
            property_predicates: &property_predicates,
            use_graph_arm,
            filter,
            view,
            collapse,
            graph_options,
            include_snippets,
            include_hints,
        }),
        Request::Metrics { scope } => {
            reader.metrics(scope.as_deref()).map_err(crate::failure::Failure::read)
        }
        Request::Vectors { handle } => {
            reader.vectors(&handle).map_err(crate::failure::Failure::read)
        }
        Request::Indexed { handle, key, offset, limit } => reader
            .indexed(
                &handle,
                key.as_deref(),
                offset.parse().map_err(|_| crate::failure::Failure::read("invalid_range"))?,
                limit,
            )
            .map_err(crate::failure::Failure::read),
        Request::Export { handle, destination } => reader
            .export_to(&handle, Path::new(&destination))
            .map_err(crate::failure::Failure::read),
        Request::WorkspaceValidate { workspace } => reader.workspace_validate(workspace),
        #[cfg(test)]
        Request::WorkspaceSave { destination, saved_queries, bookmarks } => {
            let queries: Vec<crate::storage::workspace::SavedQueryV1> = if saved_queries.is_null() {
                Vec::new()
            } else {
                serde_json::from_value(saved_queries)
                    .map_err(|_| crate::failure::Failure::read("invalid_workspace"))?
            };
            let bm: Vec<crate::storage::workspace::BookmarkSaveInput> = if bookmarks.is_null() {
                Vec::new()
            } else {
                serde_json::from_value(bookmarks)
                    .map_err(|_| crate::failure::Failure::read("invalid_workspace"))?
            };
            reader
                .workspace_save_direct(&destination, queries, bm)
                .map_err(crate::failure::Failure::read)
        }
        #[cfg(test)]
        Request::FilteredExport { destination, format, source, include_body_preview, max_rows } => {
            reader
                .filtered_export_direct(crate::storage::filtered_export::FilteredExportRequest {
                    destination,
                    format,
                    source,
                    include_body_preview,
                    max_rows,
                })
                .map_err(crate::failure::Failure::read)
        }
        Request::Close {} => Err(crate::failure::Failure::read("close_required")),
    }
}
pub(crate) fn run() -> Result<(), &'static str> {
    let mut stream = inherited_socket()?;
    let initial: Initial =
        serde_json::from_value(receive(&mut stream)?).map_err(|_| "invalid_pair")?;
    if initial.build != BUILD || initial.protocol != 1 {
        return Err("invalid_pair");
    }
    let scratch = std::env::var_os("TMPDIR").ok_or("invalid_environment")?;
    let view = Path::new(initial.model_view.as_deref().ok_or("invalid_environment")?);
    let work = Path::new(&scratch);
    if work.canonicalize().map_err(|_| "invalid_environment")? != work
        || view.canonicalize().map_err(|_| "invalid_environment")? != view
        || work.parent() != view.parent()
        || work.file_name() != Some(std::ffi::OsStr::new("work"))
        || view.file_name() != Some(std::ffi::OsStr::new("view"))
    {
        return Err("invalid_environment");
    }
    let expected = std::collections::BTreeMap::from([
        ("TMPDIR".to_string(), scratch.to_string_lossy().to_string()),
        ("LANG".into(), "C.UTF-8".into()),
        ("LC_ALL".into(), "C.UTF-8".into()),
        ("FATHOMDB_EMBED_DEVICE".into(), "cpu".into()),
        ("RAYON_NUM_THREADS".into(), "1".into()),
        ("XDG_CACHE_HOME".into(), view.to_string_lossy().to_string()),
    ]);
    if std::env::vars().collect::<std::collections::BTreeMap<_, _>>() != expected {
        return Err("invalid_environment");
    }
    let admitted = match crate::admission::admit(Path::new(&initial.path)) {
        Ok(admitted) => admitted,
        Err(failure) => {
            send(&mut stream, &failure.json())?;
            return Err(failure.error);
        }
    };
    let mut source_cache = None;
    let snapshot = match (initial.model_cache.as_deref(), initial.model_view.as_deref()) {
        (Some(cache), Some(view))
            if cfg!(feature = "cached-cpu")
                && model::ready(&admitted.path, admitted.immutable || admitted.quiescent) =>
        {
            let work = Path::new(&scratch);
            let view = Path::new(view);
            if work.parent() != view.parent()
                || work.file_name() != Some(std::ffi::OsStr::new("work"))
                || view.file_name() != Some(std::ffi::OsStr::new("view"))
            {
                return Err("invalid_environment");
            }
            source_cache = Path::new(cache).canonicalize().ok();
            match source_cache
                .as_ref()
                .ok_or("model_unavailable")
                .and_then(|cache| model::Snapshot::new(cache, view))
            {
                Ok(snapshot) => {
                    if model::confine(&[admitted.path.parent().ok_or("invalid_path")?, work], view)
                        .is_ok()
                    {
                        model::deny_dense_writes()?;
                        Some(snapshot)
                    } else {
                        None
                    }
                }
                Err(_) => None,
            }
        }
        _ => None,
    };
    match Session::attach_admitted(admitted, initial.policy, snapshot.is_some()) {
        Err(failure) => {
            send(&mut stream, &failure.json())?;
            Err(failure.error)
        }
        Ok(mut session) => {
            session.private_root =
                work.parent().map(|p| p.canonicalize().unwrap_or_else(|_| p.to_path_buf()));
            session.source_cache = source_cache;
            session.source_cache_hint =
                initial.model_cache.as_deref().map(std::path::PathBuf::from);
            let mut reader = Reader::new(session);
            send(
                &mut stream,
                &json!({"status":"complete","attachment":reader.attachment,"composition":if reader.session.cached_cpu{"sealed-cache-cpu-v1"}else{"cleared-env-v2"}}),
            )?;
            enum PendingSink {
                RetainedExport {
                    nonce: String,
                    handle: String,
                    destination: String,
                },
                WorkspaceSave {
                    nonce: String,
                    prepared: crate::storage::workspace::PreparedWorkspaceSave,
                },
                FilteredExport {
                    nonce: String,
                    prepared: Box<crate::storage::filtered_export::PreparedFilteredExport>,
                },
            }
            #[cfg(feature = "fixture-control")]
            let mut pause = None;
            let mut pending_sink: Option<PendingSink> = None;
            loop {
                let message: Message =
                    serde_json::from_value(receive(&mut stream)?).map_err(|_| "invalid_frame")?;
                let request = match message {
                    Message::Read { request } => {
                        pending_sink = None;
                        request
                    }
                    Message::PrepareExport { handle, destination } => {
                        pending_sink = None;
                        let response =
                            match reader.authorize_export(&handle, Path::new(&destination)) {
                                Ok(mut response) => {
                                    let nonce = crate::storage::nonce();
                                    response["nonce"] = json!(nonce);
                                    pending_sink = Some(PendingSink::RetainedExport {
                                        nonce,
                                        handle,
                                        destination: response["destination"]
                                            .as_str()
                                            .ok_or("invalid_destination")?
                                            .to_string(),
                                    });
                                    response
                                }
                                Err(code) => crate::failure::Failure::read(code).json(),
                            };
                        send(&mut stream, &response)?;
                        continue;
                    }
                    Message::ExportSink { nonce } => {
                        let file = crate::process::receive_fd(&stream)?;
                        let response = match pending_sink.take() {
                            Some(PendingSink::RetainedExport {
                                nonce: expected,
                                handle,
                                destination,
                            }) if nonce == expected => reader
                                .export_to_sink(&handle, Path::new(&destination), Some(file))
                                .unwrap_or_else(|code| crate::failure::Failure::read(code).json()),
                            _ => crate::failure::Failure::read("invalid_sink").json(),
                        };
                        send(&mut stream, &response)?;
                        continue;
                    }
                    Message::PrepareWorkspaceSave { destination, saved_queries, bookmarks } => {
                        pending_sink = None;
                        let response = (|| -> Result<Value, &'static str> {
                            let queries: Vec<crate::storage::workspace::SavedQueryV1> =
                                serde_json::from_value(saved_queries)
                                    .map_err(|_| "invalid_workspace")?;
                            let bm: Vec<crate::storage::workspace::BookmarkSaveInput> =
                                serde_json::from_value(bookmarks)
                                    .map_err(|_| "invalid_workspace")?;
                            let prepared =
                                reader.prepare_workspace_save(&destination, queries, bm)?;
                            let nonce = crate::storage::nonce();
                            let reply = json!({
                                "status": "complete",
                                "destination": prepared.destination,
                                "parent_device": prepared.parent_device.to_string(),
                                "parent_inode": prepared.parent_inode.to_string(),
                                "nonce": nonce,
                            });
                            pending_sink = Some(PendingSink::WorkspaceSave { nonce, prepared });
                            Ok(reply)
                        })()
                        .unwrap_or_else(|code| crate::failure::Failure::read(code).json());
                        send(&mut stream, &response)?;
                        continue;
                    }
                    Message::WorkspaceSaveSink { nonce } => {
                        let file = crate::process::receive_fd(&stream)?;
                        let response = match pending_sink.take() {
                            Some(PendingSink::WorkspaceSave { nonce: expected, prepared })
                                if nonce == expected =>
                            {
                                reader.workspace_save_to_sink(prepared, file).unwrap_or_else(
                                    |code| crate::failure::Failure::read(code).json(),
                                )
                            }
                            _ => crate::failure::Failure::read("invalid_sink").json(),
                        };
                        send(&mut stream, &response)?;
                        continue;
                    }
                    Message::PrepareWorkspaceLoad { path } => {
                        pending_sink = None;
                        let response = reader
                            .prepare_workspace_load(&path)
                            .unwrap_or_else(|code| crate::failure::Failure::read(code).json());
                        send(&mut stream, &response)?;
                        continue;
                    }
                    Message::ValidateWorkspace { workspace } => {
                        pending_sink = None;
                        let response = match reader.workspace_validate(workspace) {
                            Ok(value) => value,
                            Err(failure) => failure.json(),
                        };
                        send(&mut stream, &response)?;
                        continue;
                    }
                    Message::PrepareFilteredExport { request } => {
                        pending_sink = None;
                        let response = (|| -> Result<Value, &'static str> {
                            let parsed: crate::storage::filtered_export::FilteredExportRequest =
                                serde_json::from_value(request)
                                    .map_err(|_| "unsupported_operation")?;
                            let prepared = reader.prepare_filtered_export(parsed)?;
                            let nonce = crate::storage::nonce();
                            let reply = json!({
                                "status": "complete",
                                "destination": prepared.destination,
                                "parent_device": prepared.parent_device.to_string(),
                                "parent_inode": prepared.parent_inode.to_string(),
                                "nonce": nonce,
                            });
                            pending_sink = Some(PendingSink::FilteredExport {
                                nonce,
                                prepared: Box::new(prepared),
                            });
                            Ok(reply)
                        })()
                        .unwrap_or_else(|code| crate::failure::Failure::read(code).json());
                        send(&mut stream, &response)?;
                        continue;
                    }
                    Message::FilteredExportSink { nonce } => {
                        let file = crate::process::receive_fd(&stream)?;
                        let response = match pending_sink.take() {
                            Some(PendingSink::FilteredExport { nonce: expected, prepared })
                                if nonce == expected =>
                            {
                                reader.filtered_export_to_sink(*prepared, file).unwrap_or_else(
                                    |code| crate::failure::Failure::read(code).json(),
                                )
                            }
                            _ => crate::failure::Failure::read("invalid_sink").json(),
                        };
                        send(&mut stream, &response)?;
                        continue;
                    }
                    Message::PrepareDatabaseBackup { destination } => {
                        pending_sink = None;
                        let response = reader
                            .prepare_database_backup(&destination)
                            .unwrap_or_else(|code| crate::failure::Failure::read(code).json());
                        send(&mut stream, &response)?;
                        continue;
                    }
                    Message::PrepareDatabaseExport {
                        destination,
                        format,
                        include_vectors,
                        include_audit,
                    } => {
                        pending_sink = None;
                        let response = reader
                            .prepare_database_export(
                                &destination,
                                &format,
                                include_vectors,
                                include_audit,
                            )
                            .unwrap_or_else(|code| crate::failure::Failure::read(code).json());
                        send(&mut stream, &response)?;
                        continue;
                    }
                    Message::ResumeEngine {} => {
                        pending_sink = None;
                        let response = reader
                            .resume_engine()
                            .unwrap_or_else(|code| crate::failure::Failure::read(code).json());
                        send(&mut stream, &response)?;
                        continue;
                    }
                    #[cfg(feature = "fixture-control")]
                    Message::Fixture { control } => {
                        pending_sink = None;
                        let response = fixture(&mut reader, &mut pause, control)
                            .unwrap_or_else(|code| crate::failure::Failure::read(code).json());
                        send(&mut stream, &response)?;
                        continue;
                    }
                };
                #[cfg(feature = "fixture-control")]
                if request != json!({"op":"close"}) {
                    if let Some(duration) = pause.take() {
                        std::thread::sleep(duration);
                    }
                }
                if request == json!({"op":"close"}) {
                    let result = reader.session.close();
                    send(
                        &mut stream,
                        &match result {
                            Ok(()) => json!({"status":"complete"}),
                            Err(code) => crate::failure::Failure::read(code).json(),
                        },
                    )?;
                    break;
                }
                let response = match dispatch_result(&mut reader, request) {
                    Ok(value) => value,
                    Err(failure) => failure.json(),
                };
                send(&mut stream, &response)?;
            }
            Ok(())
        }
    }
}

#[cfg(test)]
#[path = "../tests/integration/lexical.rs"]
mod lexical_tests;

#[cfg(test)]
#[path = "../tests/integration/vector.rs"]
mod vector_tests;

#[path = "model.rs"]
pub(crate) mod model;
