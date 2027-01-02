use super::*;
use crate::mean::MEAN_VEC_PIN_THRESHOLD;
use crate::projection_runtime::PROJECTION_CURSOR_KEY;

#[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
#[derive(Default)]
struct ProjectionCommitObservation {
    input_success: usize,
    input_failure: usize,
    input_deferred: usize,
    generation_skips: usize,
    member_skips: usize,
    terminal_skips: usize,
    staged_success: usize,
    staged_failure: usize,
}

fn quote_sql_list<'a>(names: impl Iterator<Item = &'a str>) -> String {
    names.map(|name| format!("'{}'", name.replace('\'', "''"))).collect::<Vec<_>>().join(",")
}

static PROJECTION_CUSTOM_TRIGGER_CHECK_SQL: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| {
        let tables = quote_sql_list(
            fathomdb_schema::TABLE_MANIFEST
                .iter()
                .filter(|entry| entry.guard_projection_custom_triggers)
                .map(|entry| entry.name),
        );
        let builtins =
            quote_sql_list(fathomdb_schema::BUILTIN_NON_VISIBILITY_TRIGGERS.iter().copied());
        format!(
            "SELECT EXISTS(\
             SELECT 1 FROM sqlite_master \
             WHERE type='trigger' \
               AND tbl_name IN ({tables}) \
               AND name NOT LIKE '_fathomdb_read_visibility_%' \
               AND name NOT IN ({builtins}) \
             UNION ALL \
             SELECT 1 FROM sqlite_temp_master \
             WHERE type='trigger' \
               AND tbl_name IN ({tables}) \
               AND name NOT LIKE '_fathomdb_read_visibility_%'\
         )"
        )
    });

fn projection_batch_has_no_custom_triggers(connection: &Connection) -> rusqlite::Result<bool> {
    // Only authenticated built-in triggers are harmless while insertion visibility is
    // coalesced. TEMP/name-spoofed triggers stay custom.
    if !crate::vector_spans::cleanup_trigger_is_valid(connection)? {
        return Ok(false);
    }
    let unexpected: bool = connection
        .prepare_cached(PROJECTION_CUSTOM_TRIGGER_CHECK_SQL.as_str())?
        .query_row([], |row| row.get(0))?;
    Ok(!unexpected)
}

pub(crate) fn load_projection_cursor(connection: &Connection) -> rusqlite::Result<u64> {
    connection
        .prepare_cached("SELECT value FROM _fathomdb_open_state WHERE key = ?1")?
        .query_row([PROJECTION_CURSOR_KEY], |row| row.get::<_, String>(0))
        .map(|value| value.parse::<u64>().unwrap_or(0))
        .or_else(|err| match err {
            rusqlite::Error::QueryReturnedNoRows => Ok(0),
            _ => Err(err),
        })
}

pub(crate) fn store_projection_cursor(
    connection: &Connection,
    cursor: u64,
) -> rusqlite::Result<()> {
    connection
        .prepare_cached(
            "INSERT INTO _fathomdb_open_state(key, value) VALUES(?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )?
        .execute(params![PROJECTION_CURSOR_KEY, cursor.to_string()])?;
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ProjectionTerminalOwnerKind {
    Canonical,
    NonCanonical,
}

impl ProjectionTerminalOwnerKind {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Canonical => "canonical",
            Self::NonCanonical => "non_canonical",
        }
    }
}

pub(crate) fn record_projection_terminal(
    connection: &Connection,
    cursor: u64,
    state: &str,
    owner_kind: ProjectionTerminalOwnerKind,
) -> rusqlite::Result<()> {
    connection
        .prepare_cached(
            "INSERT OR IGNORE INTO _fathomdb_projection_terminal(write_cursor, state, owner_kind) VALUES(?1, ?2, ?3)",
        )?
        .execute(params![cursor, state, owner_kind.as_str()])?;
    Ok(())
}

static BATCH_UP_TO_DATE_TERMINAL_SQL_64: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| build_up_to_date_terminal_insert_sql(64));

fn build_up_to_date_terminal_insert_sql(count: usize) -> String {
    let mut sql = String::from(
        "INSERT OR IGNORE INTO _fathomdb_projection_terminal(write_cursor, state, owner_kind) VALUES ",
    );
    for idx in 0..count {
        if idx > 0 {
            sql.push(',');
        }
        let c_param = idx * 2 + 1;
        let k_param = idx * 2 + 2;
        sql.push_str(&format!("(?{c_param},'up_to_date',?{k_param})"));
    }
    sql
}

pub(crate) fn record_up_to_date_projection_terminals_batch(
    connection: &Connection,
    entries: &[(u64, ProjectionTerminalOwnerKind)],
) -> rusqlite::Result<()> {
    if entries.is_empty() {
        return Ok(());
    }
    const CHUNK_SIZE: usize = 64;
    let mut bound: Vec<rusqlite::types::ToSqlOutput<'_>> = Vec::with_capacity(CHUNK_SIZE * 2);
    for chunk in entries.chunks(CHUNK_SIZE) {
        bound.clear();
        for (cursor, owner_kind) in chunk {
            let cursor_i64 = i64::try_from(*cursor).map_err(|_| rusqlite::Error::InvalidQuery)?;
            bound.push(rusqlite::types::ToSqlOutput::Borrowed(rusqlite::types::ValueRef::Integer(
                cursor_i64,
            )));
            bound.push(rusqlite::types::ToSqlOutput::Borrowed(rusqlite::types::ValueRef::Text(
                owner_kind.as_str().as_bytes(),
            )));
        }
        if chunk.len() == CHUNK_SIZE {
            connection
                .prepare_cached(BATCH_UP_TO_DATE_TERMINAL_SQL_64.as_str())?
                .execute(rusqlite::params_from_iter(bound.iter()))?;
        } else {
            let sql = build_up_to_date_terminal_insert_sql(chunk.len());
            connection.prepare_cached(&sql)?.execute(rusqlite::params_from_iter(bound.iter()))?;
        }
    }
    Ok(())
}

pub(crate) fn terminal_state_for_cursor(
    connection: &Connection,
    cursor: u64,
) -> rusqlite::Result<Option<String>> {
    connection
        .prepare_cached("SELECT state FROM _fathomdb_projection_terminal WHERE write_cursor = ?1")?
        .query_row([cursor], |row| row.get::<_, String>(0))
        .map(Some)
        .or_else(|err| match err {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            _ => Err(err),
        })
}

pub(crate) fn projection_physical_tuple_is_empty(
    connection: &Connection,
    cursor: u64,
) -> rusqlite::Result<bool> {
    let sidecar_count: u64 = connection
        .prepare_cached(
            "SELECT COUNT(*) FROM _fathomdb_vector_rows \
             WHERE rowid=?1 OR write_cursor=?1",
        )?
        .query_row([cursor], |row| row.get(0))?;
    let vector_count: u64 = connection
        .prepare_cached(
            "SELECT (SELECT COUNT(*) FROM _fathomdb_vector_row_loc WHERE rowid=?1)
                  + (SELECT COUNT(*) FROM _fathomdb_vector_f32 WHERE rowid=?1)",
        )?
        .query_row([cursor], |row| row.get(0))?;
    Ok(sidecar_count == 0
        && vector_count == 0
        && crate::vector_spans::count_for_cursor(connection, cursor)? == 0)
}

pub(crate) fn projection_tuple_corruption() -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
        Some("projection physical tuple is partial or mismatched".to_string()),
    )
}

pub(crate) fn advance_projection_cursor(connection: &Connection) -> rusqlite::Result<u64> {
    let mut cursor = load_projection_cursor(connection)?;
    if cursor < i64::MAX as u64 {
        let cursor_i64 = cursor as i64;
        let (max_cursor, count): (Option<i64>, i64) = connection
            .prepare_cached(
                "SELECT MAX(write_cursor), COUNT(*) FROM _fathomdb_projection_terminal \
                 WHERE write_cursor > ?1",
            )?
            .query_row([cursor_i64], |row| Ok((row.get(0)?, row.get(1)?)))?;
        if let Some(max_c) = max_cursor {
            if max_c > cursor_i64 && count > 0 {
                let span = max_c - cursor_i64;
                if count == span {
                    // Contiguous suffix with no gaps: jump straight to `max_c` in 1 query.
                    cursor = max_c as u64;
                } else {
                    // A gap exists: single ordered scan stopping at the first missing cursor.
                    let mut stmt = connection.prepare_cached(
                        "SELECT write_cursor FROM _fathomdb_projection_terminal \
                         WHERE write_cursor > ?1 ORDER BY write_cursor ASC",
                    )?;
                    let mut rows = stmt.query([cursor_i64])?;
                    while let Some(row) = rows.next()? {
                        let val: i64 = row.get(0)?;
                        if val < 0 || val as u64 != cursor.saturating_add(1) {
                            break;
                        }
                        cursor = val as u64;
                        if cursor >= i64::MAX as u64 {
                            break;
                        }
                    }
                }
            }
        }
    }
    store_projection_cursor(connection, cursor)?;
    Ok(cursor)
}

pub(crate) fn commit_projection_outcomes(
    connection: &mut Connection,
    outcomes: &[ProjectionOutcome],
    shared: &ProjectionRuntimeShared,
    worker_idx: usize,
    trusted_committer: Option<crate::projection_generation::TrustedCommitter>,
) -> rusqlite::Result<()> {
    let embedder_identity = &shared.embedder_identity;
    let mc = identity_requires_mean_centering(embedder_identity);
    // EU-5f — serialize the whole commit across workers so the at-pin
    // re-quantize sees a totally-ordered history (see `commit_gate`).
    #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
    let observation_active = crate::slice30_observer::projection_is_recording();
    #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
    let mut observation_counts = if observation_active {
        let mut counts = ProjectionCommitObservation::default();
        for outcome in outcomes {
            match outcome {
                ProjectionOutcome::Success { .. } => counts.input_success += 1,
                ProjectionOutcome::Failure { .. } => counts.input_failure += 1,
                ProjectionOutcome::Deferred => counts.input_deferred += 1,
            }
        }
        Some(counts)
    } else {
        None
    };
    #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
    let observation_cursors = if observation_active {
        outcomes
            .iter()
            .filter_map(|outcome| match outcome {
                ProjectionOutcome::Success { cursor, .. }
                | ProjectionOutcome::Failure { cursor, .. } => Some(*cursor),
                ProjectionOutcome::Deferred => None,
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
    let mut observation_generation = None;
    #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
    let mut observation_commit_attempted = false;
    #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
    let mut observation_commit_succeeded = false;
    let result: rusqlite::Result<()> = (|| {
        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
        let gate_observation =
            crate::slice30_observer::projection_span("projection_commit_gate_wait");
        let _gate = shared.commit_gate.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
        {
            gate_observation.projection_result(&observation_cursors, true, Some(worker_idx));
            drop(gate_observation);
        }
        #[cfg(feature = "test-hooks")]
        if let Some((waiting, release)) = shared
            .projection_worker_before_write_lock_pause
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
        {
            waiting.wait();
            release.wait();
        }
        // Take the WAL write lock before the reads below. A deferred transaction
        // would need a read-to-write promotion while a concurrent Engine::write
        // holds its own immediate transaction, which SQLite rejects without
        // invoking the busy handler and forces the worker to recompute the batch.
        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
        let begin_observation = crate::slice30_observer::projection_span("projection_commit_begin");
        let tx = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
        {
            begin_observation.projection_result(&observation_cursors, true, Some(worker_idx));
            drop(begin_observation);
        }
        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
        let preparation_observation =
            crate::slice30_observer::projection_span("projection_commit_prepare");
        crate::frozen_read::require_clean_visibility(&tx)
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
        if dependency_closure::guard_no_pending_physical(&tx).is_err() {
            return Err(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                Some("dependency closure fences projection publication".to_string()),
            ));
        }
        let coalesce_visibility = projection_batch_has_no_custom_triggers(&tx)?;
        let trusted_commit_token = match (shared.status_cache.as_ref(), trusted_committer) {
            (Some(cache), Some(committer)) => {
                cache.prepare_trusted_commit(&tx, committer, coalesce_visibility)
            }
            (Some(cache), None) => {
                cache.invalidate_provenance_watermark();
                None
            }
            (None, _) => None,
        };
        let mut visibility_changed = false;
        let _activity = WalAttributionActivity::begin(
            Arc::clone(&shared.wal_attribution),
            WalAttributionRole::ProjectionWorker,
            worker_idx,
            "transaction_opened",
        );
        #[cfg(any(test, feature = "test-hooks"))]
        if let Some((transaction_ready, release)) = shared
            .projection_worker_transaction_pause
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
        {
            // `transaction_with_behavior(Immediate)` above has already acquired the
            // WAL write lock. The rendezvous must therefore report that SQLite fact
            // directly; WAL attribution is optional in integration builds and is
            // neither necessary nor sufficient to establish transaction ownership.
            if transaction_ready.send(()).is_ok() {
                let _ = release.recv_timeout(PROJECTION_TRANSACTION_TEST_PAUSE_RELEASE_TIMEOUT);
            }
        }
        // The accumulator is mutable process state coupled to this transaction.
        // Keep the shared value untouched while building a candidate so rollback
        // cannot count a vector or consume the pin threshold prematurely.
        let mut shared_accumulator =
            shared.mean_accumulator.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut candidate_accumulator = shared_accumulator.clone();
        // EU-5a2/EU-5f — the live pinned mean. Read once at the top; may pin
        // mid-batch (set to `Some` after a threshold-crossing row below).
        let mut current_mean: Option<Vec<f32>> = if mc {
            tx.query_row(
                "SELECT mean_vec FROM _fathomdb_embedder_profiles WHERE profile = 'default'",
                [],
                |row| row.get::<_, Option<Vec<u8>>>(0),
            )
            .ok()
            .flatten()
            .map(|bytes| decode_vector_blob(&bytes))
        } else {
            None
        };
        let mut visibility_delta = crate::write_commit::VisibilityDelta::default();
        let mut staged_events: Vec<EmbedderEvent> = Vec::new();
        let mut trigger_guard = if coalesce_visibility {
            Some(VisibilityCoalescingGuard::arm(&tx).map_err(|_| rusqlite::Error::InvalidQuery)?)
        } else {
            None
        };
        // Generation and eligibility time cannot change while this IMMEDIATE
        // transaction owns the writer lock. Read them once for the whole batch.
        let current_generation_id = projection_generation::current_generation_id(&tx)
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
        if observation_active {
            observation_generation = Some(current_generation_id.clone());
        }
        let effective_at = current_epoch_seconds();
        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
        {
            preparation_observation.projection_result(&observation_cursors, true, Some(worker_idx));
            drop(preparation_observation);
        }
        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
        let publication_observation =
            crate::slice30_observer::projection_span("projection_commit_publication");
        let has_desired_vector_attrs = !desired_vector_attr_names(&tx)?.is_empty();
        struct PendingPackedUpsert {
            rowid: i64,
            vector: Vec<f32>,
            lifecycle: u8,
            valid_from: i64,
            valid_until: i64,
            created_at: i64,
            attrs: Vec<(String, String)>,
        }
        let mut pending_packed_key: Option<(String, String, String)> = None;
        let mut pending_packed_items: Vec<PendingPackedUpsert> = Vec::new();
        let flush_pending_packed = |tx: &rusqlite::Transaction<'_>,
                                    pending_key: &mut Option<(String, String, String)>,
                                    pending_items: &mut Vec<PendingPackedUpsert>|
         -> rusqlite::Result<()> {
            if pending_items.is_empty() {
                *pending_key = None;
                return Ok(());
            }
            let (scope, kind, source_type) = pending_key.take().expect("pending packed key");
            let attr_slices: Vec<Vec<(&str, &str)>> = pending_items
                .iter()
                .map(|item| item.attrs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect())
                .collect();
            let packed_items: Vec<crate::packed_vector::PackedVecItem<'_>> = pending_items
                .iter()
                .zip(attr_slices.iter())
                .map(|(item, attrs)| crate::packed_vector::PackedVecItem {
                    rowid: item.rowid,
                    vector: &item.vector,
                    lifecycle: item.lifecycle,
                    valid_from: item.valid_from,
                    valid_until: item.valid_until,
                    created_at: item.created_at,
                    status: "",
                    attrs: attrs.as_slice(),
                })
                .collect();
            crate::packed_vector::PackedVectorStore::upsert_batch_with_source_type_on_conn(
                tx,
                &scope,
                &kind,
                &source_type,
                &packed_items,
            )
            .map_err(|err| match err {
                crate::packed_vector::PackedVecError::Sqlite(e) => e,
                _ => rusqlite::Error::InvalidQuery,
            })?;
            pending_items.clear();
            Ok(())
        };
        for outcome in outcomes {
            match outcome {
                ProjectionOutcome::Success {
                    cursor,
                    kind,
                    blob,
                    bin_blob,
                    body_length,
                    byte_end,
                    generation_id,
                } => {
                    if current_generation_id != *generation_id {
                        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
                        if let Some(counts) = observation_counts.as_mut() {
                            counts.generation_skips += 1;
                        }
                        continue;
                    }
                    if projection_generation::dense_member_kind_at(&tx, *cursor, effective_at)
                        .map_err(|_| rusqlite::Error::InvalidQuery)?
                        .as_deref()
                        != Some(kind.as_str())
                    {
                        if let Some((sup_scope, sup_kind)) =
                            vector_storage::active_only_superseded_owner_for_cursor(&tx, *cursor)?
                        {
                            if terminal_state_for_cursor(&tx, *cursor)?.is_none() {
                                if !projection_physical_tuple_is_empty(&tx, *cursor)? {
                                    return Err(projection_tuple_corruption());
                                }
                                record_projection_terminal(
                                    &tx,
                                    *cursor,
                                    "up_to_date",
                                    ProjectionTerminalOwnerKind::Canonical,
                                )?;
                                visibility_delta.record_add(
                                    &sup_scope,
                                    format!("vector_ready:{sup_kind}"),
                                    *cursor,
                                );
                                visibility_delta.record_add(
                                    &sup_scope,
                                    "vector_ready_all",
                                    *cursor,
                                );
                                visibility_changed = true;
                            }
                        }
                        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
                        if let Some(counts) = observation_counts.as_mut() {
                            counts.member_skips += 1;
                        }
                        continue;
                    }
                    if terminal_state_for_cursor(&tx, *cursor)?.is_some() {
                        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
                        if let Some(counts) = observation_counts.as_mut() {
                            counts.terminal_skips += 1;
                        }
                        continue;
                    }
                    if !projection_physical_tuple_is_empty(&tx, *cursor)? {
                        return Err(projection_tuple_corruption());
                    }
                    // Build the threshold decision in the transaction-local
                    // candidate. The shared accumulator changes only after commit.
                    let pin_mean: Option<Vec<f32>> = if mc && current_mean.is_none() {
                        match candidate_accumulator.as_mut() {
                            Some(a) => {
                                a.add(&decode_vector_blob(bin_blob));
                                if a.count() >= MEAN_VEC_PIN_THRESHOLD {
                                    let mean = a.materialize();
                                    candidate_accumulator = None;
                                    Some(mean)
                                } else {
                                    None
                                }
                            }
                            None => None,
                        }
                    } else {
                        None
                    };

                    let source_type = resolve_source_type_on(&tx, kind).map_err(|_| {
                        rusqlite::Error::SqliteFailure(
                            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CONSTRAINT),
                            Some(format!("unknown kind for source_type mapping: {kind}")),
                        )
                    })?;
                    let now_unix =
                        SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
                            as i64;
                    tx.execute(
                        "INSERT INTO _fathomdb_vector_rows(rowid, kind, write_cursor) \
                         VALUES(?1, ?2, ?3)",
                        params![cursor, kind, cursor],
                    )?;
                    tx.execute(
                        "INSERT INTO _fathomdb_vector_spans(vector_rowid,write_cursor,window_number,byte_start,byte_end,body_length) VALUES(?1,?1,0,0,?2,?3)",
                        params![cursor, byte_end, body_length],
                    )?;
                    let _ = bin_blob;
                    let (lifecycle, valid_from, valid_until, scope) =
                        vector_storage::vector_eligibility_and_scope_for_cursor(
                            &tx,
                            *cursor as i64,
                        )?;
                    let committed_scope = scope.clone();
                    let attr_owned: Vec<(String, String)> = if !has_desired_vector_attrs {
                        Vec::new()
                    } else {
                        let (body, props): (String, Option<crate::PropertyMap>) = tx
                                .query_row(
                                    "SELECT body, properties FROM canonical_nodes WHERE write_cursor = ?1 LIMIT 1",
                                    [*cursor as i64],
                                    |row| {
                                        Ok((
                                            row.get(0)?,
                                            crate::properties::decode_properties_row_col(row, 1)?,
                                        ))
                                    },
                                )
                                .optional()?
                                .unwrap_or_default();
                        crate::projection_registry::extract_vector_attrs_for_node(
                            &tx,
                            &body,
                            props.as_ref(),
                        )?
                    };
                    let vector_f32 = decode_vector_blob(blob);
                    let lc_u8 =
                        u8::try_from(lifecycle).map_err(|_| rusqlite::Error::InvalidQuery)?;
                    let same_key = pending_packed_key.as_ref().is_some_and(|(s, k, st)| {
                        s == &scope && k == kind && st == source_type.as_ref()
                    });
                    if !same_key {
                        flush_pending_packed(
                            &tx,
                            &mut pending_packed_key,
                            &mut pending_packed_items,
                        )?;
                        pending_packed_key = Some((scope, kind.clone(), source_type.into_owned()));
                    }
                    pending_packed_items.push(PendingPackedUpsert {
                        rowid: *cursor as i64,
                        vector: vector_f32,
                        lifecycle: lc_u8,
                        valid_from,
                        valid_until,
                        created_at: now_unix,
                        attrs: attr_owned,
                    });
                    record_projection_terminal(
                        &tx,
                        *cursor,
                        "up_to_date",
                        ProjectionTerminalOwnerKind::Canonical,
                    )?;
                    #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
                    if let Some(counts) = observation_counts.as_mut() {
                        counts.staged_success += 1;
                    }
                    visibility_delta.record_add(
                        &committed_scope,
                        format!("vector_ready:{kind}"),
                        *cursor,
                    );
                    visibility_delta.record_add(&committed_scope, "vector_ready_all", *cursor);
                    visibility_changed = true;

                    // EU-5f — this row crossed the threshold: flush all vectors up to
                    // this threshold-crossing row, then pin the mean and re-quantize
                    // every row written so far within the same tx.
                    if let Some(mean) = pin_mean {
                        flush_pending_packed(
                            &tx,
                            &mut pending_packed_key,
                            &mut pending_packed_items,
                        )?;
                        let doc_count =
                            crate::packed_vector::PackedVectorStore::set_mean_and_requantize_on_conn(
                                &tx,
                                Some(&mean),
                            )
                            .map_err(|_| {
                                rusqlite::Error::SqliteFailure(
                                    rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_ERROR),
                                    Some("mean-centering re-quantize pass failed".to_string()),
                                )
                            })? as u64;
                        visibility_delta.record_global_struct();
                        staged_events.push(EmbedderEvent::MeanVecPinned {
                            dim: u32::try_from(mean.len()).unwrap_or(u32::MAX),
                            doc_count,
                        });
                        current_mean = Some(mean);
                    }
                }
                ProjectionOutcome::Failure { cursor, failure_code, generation_id } => {
                    flush_pending_packed(&tx, &mut pending_packed_key, &mut pending_packed_items)?;
                    if current_generation_id != *generation_id {
                        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
                        if let Some(counts) = observation_counts.as_mut() {
                            counts.generation_skips += 1;
                        }
                        continue;
                    }
                    let Some(failed_kind) =
                        projection_generation::dense_member_kind_at(&tx, *cursor, effective_at)
                            .map_err(|_| rusqlite::Error::InvalidQuery)?
                    else {
                        if let Some((sup_scope, sup_kind)) =
                            vector_storage::active_only_superseded_owner_for_cursor(&tx, *cursor)?
                        {
                            if terminal_state_for_cursor(&tx, *cursor)?.is_none() {
                                if !projection_physical_tuple_is_empty(&tx, *cursor)? {
                                    return Err(projection_tuple_corruption());
                                }
                                record_projection_terminal(
                                    &tx,
                                    *cursor,
                                    "up_to_date",
                                    ProjectionTerminalOwnerKind::Canonical,
                                )?;
                                visibility_delta.record_add(
                                    &sup_scope,
                                    format!("vector_ready:{sup_kind}"),
                                    *cursor,
                                );
                                visibility_delta.record_add(
                                    &sup_scope,
                                    "vector_ready_all",
                                    *cursor,
                                );
                                visibility_changed = true;
                            }
                        }
                        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
                        if let Some(counts) = observation_counts.as_mut() {
                            counts.member_skips += 1;
                        }
                        continue;
                    };
                    if terminal_state_for_cursor(&tx, *cursor)?.is_some() {
                        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
                        if let Some(counts) = observation_counts.as_mut() {
                            counts.terminal_skips += 1;
                        }
                        continue;
                    }
                    if !projection_physical_tuple_is_empty(&tx, *cursor)? {
                        return Err(projection_tuple_corruption());
                    }
                    let row_scope: String = tx
                        .query_row(
                            "SELECT COALESCE((SELECT scope FROM canonical_nodes WHERE write_cursor = ?1 UNION ALL SELECT scope FROM canonical_edges WHERE write_cursor = ?1 LIMIT 1), '')",
                            [cursor],
                            |row| row.get(0),
                        )
                        .unwrap_or_default();
                    let existing: u64 = tx.query_row(
                        "SELECT COUNT(*) FROM operational_mutations
                         WHERE collection_name = 'projection_failures'
                           AND json_extract(payload_json, '$.write_cursor') = ?1",
                        [cursor],
                        |row| row.get(0),
                    )?;
                    if existing == 0 {
                        let payload = format!(
                            r#"{{"write_cursor":{cursor},"failure_code":"{failure_code}","recorded_at":0}}"#
                        );
                        tx.execute(
                            "INSERT INTO operational_mutations(
                                collection_name, record_key, op_kind, payload_json, schema_id, write_cursor, scope
                             ) VALUES('projection_failures', ?1, 'append', ?2, NULL, ?3, ?4)",
                            params![cursor.to_string(), payload, cursor, row_scope],
                        )?;
                    }
                    record_projection_terminal(
                        &tx,
                        *cursor,
                        "failed",
                        ProjectionTerminalOwnerKind::Canonical,
                    )?;
                    #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
                    if let Some(counts) = observation_counts.as_mut() {
                        counts.staged_failure += 1;
                    }
                    visibility_delta.record_add(
                        &row_scope,
                        format!("vector_ready:{failed_kind}"),
                        *cursor,
                    );
                    visibility_delta.record_add(&row_scope, "vector_ready_all", *cursor);
                    visibility_changed = true;
                }
                // 0.8.20 Slice 20c fix-4 (codex §9 round 3 [P1]) — record NOTHING.
                //
                // No `projection_failures` audit row (an ABSENT embedder is an
                // environment fact, not an embed failure) and, decisively, no
                // terminal: the row keeps `terminal IS NULL`, so
                // `advance_projection_cursor` below cannot step over it, the shared
                // `connection_has_pending_projection_work` predicate still reports it
                // outstanding, and `derive_dense_readiness` therefore reads
                // `embedding`. That is the ONLY torn state
                // `dev/design/record-lifecycle-protocol/projection-registry-and-async-embed.md`
                // §4.1 invariant 1 tolerates; the alternative — the enqueue-side gate
                // — puts an `'up_to_date'` terminal on an ENROLLED row with no
                // vector, which is the torn `ready` that invariant calls FORBIDDEN.
                //
                // Q6a graceful-absent governs ROLE DECLARATION ("you declared a
                // projection I cannot build yet" -> defer + graft), i.e. the
                // NOT-yet-enrolled case fix-1/fix-2 handle. Once a kind IS enrolled,
                // §4.1 invariant 1 governs. (HITL ruling, 0.8.20 Slice 20c fix-4.)
                //
                // Consumer-visible consequence, accepted deliberately and pinned by
                // `slice20c_flush_barrier`: for the REST of that no-embedder session
                // `dense_readiness` stays `embedding` and `drain` burns its timeout
                // into `EngineError::Scheduler`. Loud and recoverable, rather than
                // silent and lost.
                ProjectionOutcome::Deferred => {}
            }
        }
        flush_pending_packed(&tx, &mut pending_packed_key, &mut pending_packed_items)?;
        // 0.7.2 PR-2bc S2 — the AUTOMATIC in-ingest drift detector (EWMA recent
        // mean + cos-threshold + debounce + 200k cap + `MeanRecomputeDeferred`)
        // was CARVED OUT and DEFERRED to 0.8.x; its recall premise was refuted
        // (the mean is a non-lever) and the benefit is unmeasured. The mean is
        // refreshed only on demand via `Engine::recompute_mean` (the
        // `doctor recompute-mean` verb). See `dev/design/embedder.md` §0.3 and
        // `dev/plans/prompts/0.8.x-auto-mean-drift-DEFERRED.md`. Nothing here
        // mutates `mean_vec` after the initial pin.

        advance_projection_cursor(&tx)?;
        #[cfg(any(test, feature = "test-hooks"))]
        match shared.force_projection_commit_failure.swap(0, Ordering::SeqCst) {
            1 => {
                return Err(rusqlite::Error::SqliteFailure(
                    rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                    Some("forced projection commit failure".to_string()),
                ));
            }
            2 => return Err(rusqlite::Error::InvalidQuery),
            _ => {}
        }
        if coalesce_visibility && visibility_changed {
            visibility_delta.apply(&tx)?;
        }
        if let Some(trigger_guard) = trigger_guard.as_mut() {
            trigger_guard.restore().map_err(|_| rusqlite::Error::InvalidQuery)?;
        }
        drop(trigger_guard);
        let prepared_commit_advance =
            match (shared.status_cache.as_ref(), trusted_commit_token.as_ref()) {
                (Some(cache), Some(_)) if coalesce_visibility => {
                    cache.capture_trusted_commit_advance(&tx)
                }
                (Some(cache), _) => {
                    cache.invalidate_provenance_watermark();
                    None
                }
                (None, _) => None,
            };
        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
        {
            publication_observation.projection_result(&observation_cursors, true, Some(worker_idx));
            drop(publication_observation);
        }
        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
        let sqlite_observation =
            crate::slice30_observer::projection_span("projection_commit_sqlite");
        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
        {
            observation_commit_attempted = true;
        }
        tx.commit()?;
        if let (Some(cache), Some(token), Some(advance)) =
            (shared.status_cache.as_ref(), trusted_commit_token, prepared_commit_advance)
        {
            cache.complete_trusted_commit(token, advance);
        }
        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
        {
            observation_commit_succeeded = true;
        }
        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
        {
            sqlite_observation.projection_result(&observation_cursors, true, Some(worker_idx));
            drop(sqlite_observation);
        }
        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
        let completion_observation =
            crate::slice30_observer::projection_span("projection_commit_completion");
        // Commit and the accumulator transition become visible together. On every
        // earlier error the transaction and the local candidate drop, leaving the
        // runtime state exactly as it was before this attempt.
        *shared_accumulator = candidate_accumulator;
        // EU-5f — publish MeanVecPinned only after the pin tx is durable, so a
        // rolled-back pin never emits a spurious event.
        if !staged_events.is_empty() {
            if let Ok(mut events) = shared.pending_events.lock() {
                events.extend(staged_events);
            }
        }
        #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
        {
            completion_observation.projection_result(&observation_cursors, true, Some(worker_idx));
            drop(completion_observation);
        }
        Ok(())
    })();
    #[cfg(all(feature = "slice30-observer", feature = "test-hooks"))]
    if let Some(counts) = observation_counts {
        // The closure has released transaction, gate and accumulator ownership.
        // A failed COMMIT is unavailable; it must not masquerade as zero publication.
        let committed_success = if observation_commit_succeeded {
            Some(counts.staged_success)
        } else if !observation_commit_attempted {
            Some(0)
        } else {
            None
        };
        let committed_failure = if observation_commit_succeeded {
            Some(counts.staged_failure)
        } else if !observation_commit_attempted {
            Some(0)
        } else {
            None
        };
        let publication_state = if observation_commit_succeeded {
            "committed"
        } else if observation_commit_attempted {
            "unavailable"
        } else {
            "not_committed"
        };
        let status = if result.is_ok() {
            "ok"
        } else if observation_commit_attempted && !observation_commit_succeeded {
            "unavailable"
        } else {
            "error"
        };
        crate::slice30_observer::projection_commit_outcome(
            status,
            serde_json::json!({
                "cursors":observation_cursors,
                "generation_id":observation_generation.as_ref().map(|generation| generation.as_str()),
                "input_success":counts.input_success, "input_failure":counts.input_failure,
                "input_deferred":counts.input_deferred, "generation_skips":counts.generation_skips,
                "member_skips":counts.member_skips, "terminal_skips":counts.terminal_skips,
                "staged_success":counts.staged_success, "staged_failure":counts.staged_failure,
                "commit_attempted":observation_commit_attempted,
                "committed_success":committed_success, "committed_failure":committed_failure,
                "publication_state":publication_state
            }),
        );
    }
    result
}

impl Engine {
    /// Attempt worker-success publication with an explicitly captured epoch.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn publish_projection_success_for_test(
        &self,
        cursor: u64,
        kind: &str,
        generation_id: ProjectionGenerationId,
    ) -> Result<(), EngineError> {
        let _operation = self.ensure_open()?;
        let vector =
            vec![0.25_f32; self.projection_runtime.shared.embedder_identity.dimension as usize];
        let blob = encode_vector_blob(&vector);
        let body_length: usize = {
            let guard = self.connection.lock().map_err(|_| EngineError::Storage)?;
            let connection = guard.as_ref().ok_or(EngineError::Closing)?;
            connection.query_row(
                "SELECT length(CAST(body AS BLOB)) FROM canonical_nodes WHERE write_cursor=?1 UNION ALL SELECT length(CAST(body AS BLOB)) FROM canonical_edges WHERE write_cursor=?1 LIMIT 1",
                [cursor], |row| row.get(0),
            ).optional().map_err(|_| EngineError::Storage)?.unwrap_or(0)
        };
        let outcome = ProjectionOutcome::Success {
            cursor,
            kind: kind.to_string(),
            blob: blob.clone(),
            bin_blob: blob,
            body_length,
            byte_end: None,
            generation_id,
        };
        let mut connection = open_runtime_connection(
            &self.projection_runtime.shared.path,
            self.projection_runtime.shared.sync_mode,
            self.projection_runtime.shared.wal_replication_mode,
            ManagedConnectionCategory::ProjectionWorker,
            &self.projection_runtime.shared.managed_connections,
        )
        .map_err(|_| EngineError::Storage)?;
        commit_projection_outcomes(
            &mut connection,
            &[outcome],
            &self.projection_runtime.shared,
            0,
            None,
        )
        .map_err(|_| EngineError::Storage)
    }
}

#[cfg(test)]
mod span_trigger_tests {
    use super::*;

    #[test]
    fn owned_span_cleanup_allows_coalescing_but_custom_span_triggers_do_not() {
        crate::configure_runtime_for_open().unwrap();
        let connection = Connection::open_in_memory().unwrap();
        fathomdb_schema::migrate(&connection).unwrap();
        assert!(projection_batch_has_no_custom_triggers(&connection).unwrap());
        for temp in ["", "TEMP "] {
            connection.execute_batch(&format!("CREATE {temp}TRIGGER custom_span AFTER INSERT ON _fathomdb_vector_spans BEGIN SELECT 1; END;")).unwrap();
            assert!(!projection_batch_has_no_custom_triggers(&connection).unwrap());
            connection.execute_batch("DROP TRIGGER custom_span").unwrap();
        }
    }
}
