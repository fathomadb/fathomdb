use super::*;

pub(crate) const DEFAULT_VECTOR_PROFILE: &str = "default";
#[cfg(feature = "legacy-vec0-migrate")]
pub(crate) const DEFAULT_VECTOR_PARTITION: &str = "vector_default";

pub(crate) fn load_default_profile(connection: &Connection) -> rusqlite::Result<EmbedderIdentity> {
    connection.query_row(
        "SELECT name, revision, dimension FROM _fathomdb_embedder_profiles WHERE profile = ?1",
        [DEFAULT_VECTOR_PROFILE],
        |row| {
            Ok(EmbedderIdentity::new(
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, u32>(2)?,
            ))
        },
    )
}

pub(crate) fn default_profile_dimension(connection: &Connection) -> Result<u32, EngineError> {
    load_default_profile(connection)
        .map(|identity| identity.dimension)
        .map_err(|_| EngineError::Storage)
}

pub(crate) fn kind_is_vector_indexed(
    connection: &Connection,
    kind: &str,
) -> Result<bool, EngineError> {
    connection
        .prepare_cached("SELECT 1 FROM _fathomdb_vector_kinds WHERE kind = ?1")
        .map_err(|_| EngineError::Storage)?
        .query_row([kind], |_row| Ok(()))
        .map(|_| true)
        .or_else(|err| match err {
            rusqlite::Error::QueryReturnedNoRows => Ok(false),
            _ => Err(EngineError::Storage),
        })
}

/// Legacy pre-41 `vec0` metadata budget (retained strictly for `38 -> 39 -> 40 -> 41`
/// upgrades under `legacy-vec0-migrate`). Schema 41 Path A has no 8-slot cap.
#[cfg(feature = "legacy-vec0-migrate")]
const MAX_VEC0_NODE_PROPERTY_SLOTS: usize = 8;

#[cfg(feature = "legacy-vec0-migrate")]
fn vector_partition_create_sql_with_scope(
    dimension: u32,
    if_not_exists: bool,
    attr_cols: &[String],
    include_scope: bool,
) -> String {
    let guard = if if_not_exists { "IF NOT EXISTS " } else { "" };
    let scope_col = if include_scope { ",scope TEXT" } else { "" };
    let mut attrs = String::new();
    for col in attr_cols {
        attrs.push_str(&format!(",{col} TEXT"));
    }
    format!(
        "CREATE VIRTUAL TABLE {guard}{DEFAULT_VECTOR_PARTITION} USING vec0(\
            embedding float[{dimension}],\
            embedding_bin bit[{dimension}],\
            source_type TEXT partition key,\
            kind TEXT,\
            created_at INTEGER,\
            status TEXT,lifecycle INTEGER,valid_from INTEGER,valid_until INTEGER{scope_col}{attrs},chunk_size=64\
         )"
    )
}

#[cfg(feature = "legacy-vec0-migrate")]
fn vector_partition_create_sql(
    dimension: u32,
    if_not_exists: bool,
    attr_cols: &[String],
) -> String {
    vector_partition_create_sql_with_scope(dimension, if_not_exists, attr_cols, true)
}

#[cfg(feature = "legacy-vec0-migrate")]
pub(crate) fn vector_partition_dimension(conn: &Connection) -> rusqlite::Result<Option<u32>> {
    let sql: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name=?1",
            [DEFAULT_VECTOR_PARTITION],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    let Some(sql) = sql else {
        return Ok(None);
    };
    let lower = sql.to_ascii_lowercase();
    let Some((_, after)) = lower.split_once("embedding float[") else {
        return Err(rusqlite::Error::InvalidQuery);
    };
    let Some((digits, _)) = after.split_once(']') else {
        return Err(rusqlite::Error::InvalidQuery);
    };
    let dim = digits.trim().parse::<u32>().map_err(|_| rusqlite::Error::InvalidQuery)?;
    Ok(Some(dim))
}

#[cfg(feature = "legacy-vec0-migrate")]
pub(crate) fn attr_vec0_column(name: &str) -> String {
    let mut s = String::from("attr_");
    for b in name.as_bytes() {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// Inverse of legacy `attr_<hex>` column naming, retained for `40 -> 41` migration.
#[cfg(feature = "legacy-vec0-migrate")]
pub(crate) fn decode_attr_vec0_column(col: &str) -> Option<String> {
    let hex = col.strip_prefix("attr_")?;
    if hex.is_empty() || hex.len() % 2 != 0 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes = Vec::with_capacity(hex.len() / 2);
    let raw = hex.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        let hi = (raw[i] as char).to_digit(16)?;
        let lo = (raw[i + 1] as char).to_digit(16)?;
        bytes.push((hi * 16 + lo) as u8);
        i += 2;
    }
    String::from_utf8(bytes).ok()
}

/// All declared node `Filterable` logical property names in deterministic sorted order.
/// Path A (`_fathomdb_vector_chunk_attrs`) lifts `vec0`'s 8-slot metadata cap (`H3`).
pub(crate) fn desired_vector_attr_names(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    let registry = load_projection_registry(conn)?;
    let mut names: Vec<String> = registry
        .iter()
        .filter(|((entity_class, _), stored)| {
            *entity_class == PropertyEntityClass::Node
                && stored.roles.contains(&ProjectionRole::Filterable)
        })
        .map(|((_, name), _)| name.clone())
        .collect();
    names.sort();
    Ok(names)
}

#[cfg(feature = "legacy-vec0-migrate")]
fn desired_legacy_vec0_attr_columns(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    Ok(desired_vector_attr_names(conn)?
        .into_iter()
        .take(MAX_VEC0_NODE_PROPERTY_SLOTS)
        .map(|name| attr_vec0_column(&name))
        .collect())
}

#[cfg(feature = "legacy-vec0-migrate")]
pub(crate) fn vector_partition_column_tokens(
    conn: &Connection,
) -> rusqlite::Result<Option<Vec<String>>> {
    let sql: Option<String> = conn
        .prepare_cached("SELECT sql FROM sqlite_master WHERE type='table' AND name=?1")
        .and_then(|mut statement| {
            statement.query_row([DEFAULT_VECTOR_PARTITION], |row| row.get::<_, String>(0))
        })
        .optional()?;
    let Some(sql) = sql else {
        return Ok(None);
    };
    let mut tokens: Vec<String> = Vec::new();
    let mut token = String::new();
    let flush = |token: &mut String, tokens: &mut Vec<String>| {
        if !token.is_empty() {
            if !tokens.contains(token) {
                tokens.push(token.clone());
            }
            token.clear();
        }
    };
    for ch in sql.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            token.push(ch);
        } else {
            flush(&mut token, &mut tokens);
        }
    }
    flush(&mut token, &mut tokens);
    Ok(Some(tokens))
}

#[cfg(feature = "legacy-vec0-migrate")]
pub(crate) fn vector_partition_has_scope_column(conn: &Connection) -> rusqlite::Result<bool> {
    let Some(tokens) = vector_partition_column_tokens(conn)? else {
        return Ok(false);
    };
    Ok(tokens.iter().any(|t| t == "scope"))
}

#[cfg(feature = "legacy-vec0-migrate")]
pub(crate) fn actual_vector_attr_columns(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    let Some(tokens) = vector_partition_column_tokens(conn)? else {
        return Ok(Vec::new());
    };
    let mut cols: Vec<String> =
        tokens.into_iter().filter(|token| decode_attr_vec0_column(token).is_some()).collect();
    cols.sort();
    Ok(cols)
}

fn map_packed_err_to_sqlite(err: crate::packed_vector::PackedVecError) -> rusqlite::Error {
    match err {
        crate::packed_vector::PackedVecError::Sqlite(e) => e,
        _ => rusqlite::Error::InvalidQuery,
    }
}

/// Delete one Path A vector row by `vector_rowid` (zeroing slots under `secure_delete = ON`).
pub(crate) fn delete_vector_partition_row(
    conn: &Connection,
    rowid: i64,
) -> rusqlite::Result<usize> {
    let deleted = crate::packed_vector::PackedVectorStore::delete_rowid_by_conn(conn, rowid)
        .map_err(map_packed_err_to_sqlite)?;
    Ok(usize::from(deleted))
}

/// Legacy pre-41 `vec0` attribute/scope reshape retained exclusively for
/// `38 -> 39` multi-hop upgrades (`apply_39_pre_stamp`) under `legacy-vec0-migrate`.
#[cfg(feature = "legacy-vec0-migrate")]
pub(crate) fn reconcile_legacy_vec0_attr_columns(
    conn: &Connection,
    dimension: u32,
) -> rusqlite::Result<bool> {
    let table_exists: bool = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1",
            [DEFAULT_VECTOR_PARTITION],
            |_| Ok(true),
        )
        .optional()?
        .unwrap_or(false);
    if !table_exists {
        return Ok(false);
    }
    let desired = desired_legacy_vec0_attr_columns(conn)?;
    let actual = actual_vector_attr_columns(conn)?;
    let has_scope = vector_partition_has_scope_column(conn)?;
    if desired == actual && has_scope {
        return Ok(false);
    }
    reshape_vector_partition_nondestructive(conn, dimension, &desired, &actual, false, has_scope)?;
    Ok(true)
}

/// Durable `_fathomdb_open_state` key recording the SHA-256 digest of the
/// reconciled `Node + Filterable` `(name, source)` projection specification.
pub(crate) const VECTOR_ATTR_DIGEST_KEY: &str = "_fathomdb_vector_attr_digest";

/// Compute the sorted `Node + Filterable` property names alongside a canonical
/// SHA-256 hex digest over `(name, source)` pairs so clean reopens can skip
/// Path A chunk-attr backfills with zero writes (including under Inspector's
/// `deny_dense_writes()` authorizer when numeric or unpopulated `Filterable`
/// keys exist).
fn desired_vector_attr_digest(conn: &Connection) -> rusqlite::Result<(Vec<String>, String)> {
    use sha2::{Digest as _, Sha256};

    let registry = load_projection_registry(conn)?;
    let mut names = Vec::new();
    let mut hasher = Sha256::new();
    hasher.update(b"fathomdb-vector-attr-spec-v1\0");
    for ((entity_class, name), stored) in &registry {
        if *entity_class != PropertyEntityClass::Node
            || !stored.roles.contains(&ProjectionRole::Filterable)
        {
            continue;
        }
        names.push(name.clone());
        hasher.update((name.len() as u64).to_le_bytes());
        hasher.update(name.as_bytes());
        match &stored.source {
            Some(path) => {
                hasher.update([1u8]);
                hasher.update((path.len() as u64).to_le_bytes());
                for seg in path {
                    hasher.update((seg.len() as u64).to_le_bytes());
                    hasher.update(seg.as_bytes());
                }
            }
            None => hasher.update([0u8]),
        }
    }
    names.sort();
    let digest = crate::identity::hex_encode(&hasher.finalize());
    Ok((names, digest))
}

/// Persist the current `Node + Filterable` `(name, source)` digest in
/// `_fathomdb_open_state` so subsequent clean opens perform zero writes.
pub(crate) fn record_vector_attr_digest(conn: &Connection) -> rusqlite::Result<()> {
    let (_desired, digest) = desired_vector_attr_digest(conn)?;
    write_vector_attr_digest(conn, &digest)
}

fn write_vector_attr_digest(conn: &Connection, digest: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO _fathomdb_open_state(key, value) VALUES(?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        rusqlite::params![VECTOR_ATTR_DIGEST_KEY, digest],
    )?;
    Ok(())
}

/// Reconcile Path A `_fathomdb_vector_chunk_attrs` with the durable projection
/// registry's `Filterable` node properties (pruning dropped keys and backfilling
/// newly declared keys across live node vectors without DDL reshape).
///
/// Uses the durable `VECTOR_ATTR_DIGEST_KEY` in `_fathomdb_open_state` so clean
/// reopens with an unchanged spec and zero unregistered `_fathomdb_vector_chunk_attrs`
/// keys perform zero writes (even when numeric or unpopulated `Filterable` keys
/// are declared).
pub(crate) fn reconcile_vector_attr_columns(
    conn: &Connection,
    _dimension: u32,
) -> rusqlite::Result<bool> {
    let (desired, desired_digest) = desired_vector_attr_digest(conn)?;
    let stored_digest: Option<String> = conn
        .query_row(
            "SELECT value FROM _fathomdb_open_state WHERE key = ?1",
            [VECTOR_ATTR_DIGEST_KEY],
            |r| r.get(0),
        )
        .optional()?;

    let desired_set: std::collections::BTreeSet<&str> =
        desired.iter().map(String::as_str).collect();
    let has_unregistered: bool = {
        let mut stmt =
            conn.prepare("SELECT DISTINCT attr_key FROM _fathomdb_vector_chunk_attrs")?;
        let mut rows = stmt.query([])?;
        let mut found = false;
        while let Some(row) = rows.next()? {
            let key: String = row.get(0)?;
            if !desired_set.contains(key.as_str()) {
                found = true;
                break;
            }
        }
        found
    };

    if !has_unregistered && stored_digest.as_deref() == Some(desired_digest.as_str()) {
        return Ok(false);
    }

    let pruned = if has_unregistered {
        crate::packed_vector::PackedVectorStore::prune_unregistered_chunk_attrs_on_conn(
            conn, &desired,
        )
        .map_err(map_packed_err_to_sqlite)?
    } else {
        0
    };

    let has_rows: bool =
        conn.query_row("SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_row_loc LIMIT 1)", [], |r| {
            r.get(0)
        })?;
    let updated = if has_rows && stored_digest.as_deref() != Some(desired_digest.as_str()) {
        backfill_node_vector_attrs(conn, false)?
    } else {
        0
    };
    write_vector_attr_digest(conn, &desired_digest)?;
    Ok(pruned > 0 || updated > 0)
}

/// Refresh Path A `_fathomdb_vector_chunk_attrs` across all live node vectors
/// from canonical bodies and properties (used when a projection's nested source
/// or filterable set changes).
pub(crate) fn refresh_vector_attr_values(
    conn: &Connection,
    _dimension: u32,
) -> rusqlite::Result<()> {
    let (desired, desired_digest) = desired_vector_attr_digest(conn)?;
    crate::packed_vector::PackedVectorStore::prune_unregistered_chunk_attrs_on_conn(conn, &desired)
        .map_err(map_packed_err_to_sqlite)?;
    let has_rows: bool =
        conn.query_row("SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_row_loc LIMIT 1)", [], |r| {
            r.get(0)
        })?;
    if has_rows {
        let _ = backfill_node_vector_attrs(conn, true)?;
    }
    write_vector_attr_digest(conn, &desired_digest)?;
    Ok(())
}

fn backfill_node_vector_attrs(conn: &Connection, always_write: bool) -> rusqlite::Result<usize> {
    const STREAM_BATCH_ROWS: i64 = 256;
    let registry = load_projection_registry(conn)?;
    let mut updated = 0usize;
    let mut after_rowid = i64::MIN;
    let mut has_cursor = false;
    loop {
        let batch: Vec<(i64, i64, i64, String, Option<PropertyMap>)> = {
            let sql = if has_cursor {
                "SELECT vrl.rowid, vrl.chunk_id, vrl.slot, cn.body, cn.properties
                 FROM _fathomdb_vector_row_loc vrl
                 JOIN _fathomdb_vector_rows vr ON vr.rowid = vrl.rowid
                 JOIN canonical_nodes cn ON cn.write_cursor = vr.write_cursor
                 WHERE vrl.rowid > ?1
                 ORDER BY vrl.rowid ASC
                 LIMIT ?2"
            } else {
                "SELECT vrl.rowid, vrl.chunk_id, vrl.slot, cn.body, cn.properties
                 FROM _fathomdb_vector_row_loc vrl
                 JOIN _fathomdb_vector_rows vr ON vr.rowid = vrl.rowid
                 JOIN canonical_nodes cn ON cn.write_cursor = vr.write_cursor
                 WHERE vrl.rowid >= ?1
                 ORDER BY vrl.rowid ASC
                 LIMIT ?2"
            };
            let mut stmt = conn.prepare_cached(sql)?;
            let mapped =
                stmt.query_map(rusqlite::params![after_rowid, STREAM_BATCH_ROWS], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, String>(3)?,
                        crate::properties::decode_properties_row_col(row, 4)?,
                    ))
                })?;
            mapped.collect::<rusqlite::Result<Vec<_>>>()?
        };
        if batch.is_empty() {
            break;
        }
        type ChunkAttrBatch = Vec<(usize, Vec<(String, String)>)>;
        let mut by_chunk: std::collections::BTreeMap<i64, ChunkAttrBatch> =
            std::collections::BTreeMap::new();
        for (rowid, chunk_id, slot_i64, body, props) in batch {
            after_rowid = rowid;
            has_cursor = true;
            let owned = crate::projection_registry::extract_vector_attrs_for_node_with_registry(
                &registry,
                &body,
                props.as_ref(),
            );
            if !always_write && owned.is_empty() {
                continue;
            }
            let slot = usize::try_from(slot_i64).map_err(|_| rusqlite::Error::InvalidQuery)?;
            by_chunk.entry(chunk_id).or_default().push((slot, owned));
        }
        for (chunk_id, entries) in by_chunk {
            let ref_vecs: Vec<(usize, Vec<(&str, &str)>)> = entries
                .iter()
                .map(|(slot, owned)| {
                    (*slot, owned.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect())
                })
                .collect();
            let slice_refs: Vec<(usize, &[(&str, &str)])> =
                ref_vecs.iter().map(|(slot, refs)| (*slot, refs.as_slice())).collect();
            crate::packed_vector::PackedVectorStore::update_attrs_for_chunk_batch_on_conn(
                conn,
                chunk_id,
                &slice_refs,
            )
            .map_err(map_packed_err_to_sqlite)?;
            updated += entries.len();
        }
    }
    Ok(updated)
}

/// Refresh one reactivated node's Path A `_fathomdb_vector_chunk_attrs` in place.
pub(crate) fn refresh_vector_attr_values_for_row(
    conn: &Connection,
    rowid: i64,
    body: &str,
    properties: Option<&PropertyMap>,
) -> rusqlite::Result<()> {
    let ids = vector_ids_for_cursor(conn, rowid)?;
    if ids.is_empty() {
        return Ok(());
    }
    let owned = crate::projection_registry::extract_vector_attrs_for_node(conn, body, properties)?;
    let refs: Vec<(&str, &str)> = owned.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    for id in ids {
        match crate::packed_vector::PackedVectorStore::update_attrs_for_rowid_on_conn(
            conn, id, &refs,
        ) {
            Ok(()) | Err(crate::packed_vector::PackedVecError::NotFound(_)) => {}
            Err(err) => return Err(map_packed_err_to_sqlite(err)),
        }
    }
    Ok(())
}

/// Chunk-batched refresh of Path A `_fathomdb_vector_chunk_attrs` across multiple
/// promoted canonical nodes, loading `_fathomdb_vector_row_loc` via `json_each` and
/// writing each touched chunk's attr blobs at most once via
/// `PackedVectorStore::update_attrs_for_chunk_batch_on_conn`.
pub(crate) fn refresh_vector_attr_values_batch_on_conn(
    conn: &Connection,
    registry: &std::collections::BTreeMap<
        (crate::PropertyEntityClass, String),
        crate::projection_registry::StoredProjection,
    >,
    rows: &[(i64, &str, Option<&PropertyMap>)],
) -> rusqlite::Result<usize> {
    if rows.is_empty() {
        return Ok(0);
    }
    let row_by_cursor: std::collections::HashMap<i64, (&str, Option<&PropertyMap>)> =
        rows.iter().map(|&(cursor, body, props)| (cursor, (body, props))).collect();
    let mut cursors: Vec<i64> = rows.iter().map(|&(cursor, _, _)| cursor).collect();
    cursors.sort_unstable();
    cursors.dedup();

    type ChunkAttrBatch = Vec<(usize, Vec<(String, String)>)>;
    let mut by_chunk: std::collections::BTreeMap<i64, ChunkAttrBatch> =
        std::collections::BTreeMap::new();
    for chunk in cursors.chunks(4096) {
        let encoded = serde_json::to_string(chunk).map_err(|_| rusqlite::Error::InvalidQuery)?;
        let mut stmt = conn.prepare_cached(
            "SELECT vr.write_cursor, vrl.chunk_id, vrl.slot \
             FROM _fathomdb_vector_rows vr \
             JOIN _fathomdb_vector_row_loc vrl ON vrl.rowid = vr.rowid \
             WHERE vr.write_cursor IN (SELECT value FROM json_each(?1))",
        )?;
        let located = stmt
            .query_map([&encoded], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (cursor, chunk_id, slot_i64) in located {
            let Some(&(body, props)) = row_by_cursor.get(&cursor) else {
                continue;
            };
            let owned = crate::projection_registry::extract_vector_attrs_for_node_with_registry(
                registry, body, props,
            );
            let slot = usize::try_from(slot_i64).map_err(|_| rusqlite::Error::InvalidQuery)?;
            by_chunk.entry(chunk_id).or_default().push((slot, owned));
        }
    }
    let mut updated = 0usize;
    for (chunk_id, entries) in by_chunk {
        let ref_vecs: Vec<(usize, Vec<(&str, &str)>)> = entries
            .iter()
            .map(|(slot, owned)| {
                (*slot, owned.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect())
            })
            .collect();
        let slice_refs: Vec<(usize, &[(&str, &str)])> =
            ref_vecs.iter().map(|(slot, refs)| (*slot, refs.as_slice())).collect();
        crate::packed_vector::PackedVectorStore::update_attrs_for_chunk_batch_on_conn(
            conn,
            chunk_id,
            &slice_refs,
        )
        .map_err(map_packed_err_to_sqlite)?;
        updated += entries.len();
    }
    Ok(updated)
}

#[cfg(feature = "legacy-vec0-migrate")]
fn reshape_vector_partition_nondestructive(
    conn: &Connection,
    dimension: u32,
    desired_cols: &[String],
    actual_cols: &[String],
    refresh_values: bool,
    actual_has_scope: bool,
) -> rusqlite::Result<()> {
    // Stage: base columns + optional `scope` + every ACTUAL attribute column
    // (so no at-rest value is lost, even for a column being dropped).
    let mut stage_defs = String::new();
    let mut stage_names =
        String::from("rowid, embedding, embedding_bin, source_type, kind, created_at, status, lifecycle, valid_from, valid_until");
    if actual_has_scope {
        stage_defs.push_str(",\n             scope         TEXT");
        stage_names.push_str(", scope");
    }
    for col in actual_cols {
        stage_defs.push_str(&format!(",\n             {col} TEXT"));
        stage_names.push_str(&format!(", {col}"));
    }
    conn.execute_batch(&format!(
        "CREATE TABLE _fathomdb_vector_reshape_stage (
             rowid         INTEGER PRIMARY KEY,
             embedding     BLOB NOT NULL,
             embedding_bin BLOB NOT NULL,
             source_type   TEXT,
             kind          TEXT,
             created_at    INTEGER,
             status        TEXT,
             lifecycle     INTEGER,
             valid_from    INTEGER,
             valid_until   INTEGER{stage_defs}
         );
         INSERT INTO _fathomdb_vector_reshape_stage({stage_names})
             SELECT {stage_names} FROM {DEFAULT_VECTOR_PARTITION};
         DROP TABLE {DEFAULT_VECTOR_PARTITION};"
    ))?;

    // Recreate at the DESIRED Schema-39 8-col shape (scope + plain TEXT attr columns).
    conn.execute_batch(&vector_partition_create_sql(dimension, false, desired_cols))?;

    let mut insert_cols =
        String::from("rowid, embedding, embedding_bin, source_type, kind, created_at, status, lifecycle, valid_from, valid_until, scope");
    let mut placeholders = String::from("?1, ?2, vec_bit(?3), ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11");
    let mut stage_select_actual = String::new();
    let mut need_owner_source = false;
    let mut col_plan: Vec<(usize, Option<(String, StoredProjection)>)> =
        Vec::with_capacity(desired_cols.len());
    let registry = load_projection_registry(conn)?;
    for (idx, col) in desired_cols.iter().enumerate() {
        insert_cols.push_str(&format!(", {col}"));
        placeholders.push_str(&format!(", ?{}", 12 + idx));
        if let Some(actual_pos) = actual_cols.iter().position(|a| a == col) {
            if !refresh_values {
                stage_select_actual.push_str(&format!(", s.{col}"));
                col_plan.push((actual_pos, None));
                continue;
            }
        }
        need_owner_source = true;
        if let Some(name) = decode_attr_vec0_column(col) {
            let stored = registry
                .get(&(PropertyEntityClass::Node, name.clone()))
                .ok_or(rusqlite::Error::InvalidQuery)?
                .clone();
            col_plan.push((usize::MAX, Some((name, stored))));
        } else {
            col_plan.push((usize::MAX, None));
        }
    }

    let scope_expr =
        if actual_has_scope { "COALESCE(s.scope, '')" } else { "COALESCE(cn.scope, ce.scope, '')" };
    let select_stage_sql = if !actual_has_scope || need_owner_source {
        let extra_owner_cols = if need_owner_source { ", cn.body, cn.properties" } else { "" };
        format!(
            "SELECT s.rowid, s.embedding, s.embedding_bin, s.source_type, s.kind, s.created_at, \
             s.status, s.lifecycle, s.valid_from, s.valid_until, {scope_expr}{extra_owner_cols}{stage_select_actual} \
             FROM _fathomdb_vector_reshape_stage s \
             LEFT JOIN _fathomdb_vector_rows vr ON vr.rowid = s.rowid \
             LEFT JOIN canonical_nodes cn ON cn.write_cursor = vr.write_cursor \
             LEFT JOIN canonical_edges ce ON ce.write_cursor = vr.write_cursor"
        )
    } else {
        format!(
            "SELECT s.rowid, s.embedding, s.embedding_bin, s.source_type, s.kind, s.created_at, \
             s.status, s.lifecycle, s.valid_from, s.valid_until, {scope_expr}{stage_select_actual} \
             FROM _fathomdb_vector_reshape_stage s"
        )
    };
    let insert_sql =
        format!("INSERT INTO {DEFAULT_VECTOR_PARTITION}({insert_cols}) VALUES({placeholders})");
    {
        let mut read_stmt = conn.prepare(&select_stage_sql)?;
        let mut write_stmt = conn.prepare(&insert_sql)?;
        let mut rows = read_stmt.query([])?;
        let mut surviving_idx_map = Vec::with_capacity(col_plan.len());
        let mut next_surviving_col = if need_owner_source { 13_usize } else { 11_usize };
        for (actual_pos, back_spec) in &col_plan {
            if *actual_pos != usize::MAX && back_spec.is_none() {
                surviving_idx_map.push(Some(next_surviving_col));
                next_surviving_col += 1;
            } else {
                surviving_idx_map.push(None);
            }
        }
        while let Some(row) = rows.next()? {
            let mut binds: Vec<rusqlite::types::Value> =
                Vec::with_capacity(11 + desired_cols.len());
            for i in 0..11 {
                let val: rusqlite::types::Value = row.get(i)?;
                if i == 6 || i == 10 {
                    // status and scope: ensure non-NULL for vec0 NOT-NULL semantics
                    match val {
                        rusqlite::types::Value::Text(s) => {
                            binds.push(rusqlite::types::Value::Text(s))
                        }
                        _ => binds.push(rusqlite::types::Value::Text(String::new())),
                    }
                } else {
                    binds.push(val);
                }
            }
            let (owner_body, owner_props): (Option<String>, Option<PropertyMap>) =
                if need_owner_source {
                    (
                        row.get::<_, Option<String>>(11)?,
                        crate::properties::decode_properties_row_col(row, 12)?,
                    )
                } else {
                    (None, None)
                };
            for (slot_idx, (_, back_spec)) in col_plan.iter().enumerate() {
                if let Some(surv_col) = surviving_idx_map[slot_idx] {
                    let s: Option<String> = row.get(surv_col)?;
                    binds.push(rusqlite::types::Value::Text(s.unwrap_or_default()));
                } else if let (Some(body), Some((name, stored))) =
                    (owner_body.as_deref(), back_spec)
                {
                    let typed = crate::projection_registry::extract_typed_node_property(
                        conn,
                        body,
                        owner_props.as_ref(),
                        name,
                        stored,
                    )?;
                    binds.push(rusqlite::types::Value::Text(
                        crate::projection_registry::encode_vector_property_attr(typed.as_ref()),
                    ));
                } else {
                    binds.push(rusqlite::types::Value::Text(String::new()));
                }
            }
            write_stmt.execute(rusqlite::params_from_iter(binds.iter()))?;
        }
    }
    conn.execute_batch(
        "DELETE FROM _fathomdb_vector_reshape_stage;\nDROP TABLE _fathomdb_vector_reshape_stage;",
    )?;
    Ok(())
}

/// SQL fragment implementing the D3 `kind -> source_type` map.
/// Historical mapping oracle for the drift-detection unit test.
#[cfg(test)]
pub(crate) const KIND_TO_SOURCE_TYPE_CASE_SQL: &str = "CASE s.kind
    WHEN 'email'   THEN 'email'
    WHEN 'article' THEN 'article'
    WHEN 'paper'   THEN 'paper'
    WHEN 'meeting' THEN 'meeting'
    WHEN 'note'    THEN 'note'
    WHEN 'todo'    THEN 'todo'
    WHEN 'doc'     THEN 'article'
    ELSE 'article'
END";

pub(crate) fn encode_vector_blob(vector: &[f32]) -> Vec<u8> {
    vector.iter().flat_map(|value| value.to_le_bytes()).collect()
}

pub(crate) fn decode_vector_blob(bytes: &[u8]) -> Vec<f32> {
    debug_assert_eq!(bytes.len() % 4, 0, "f32 BLOB length must be multiple of 4");
    bytes.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

/// Hamming distance (differing bit count) between two equal-length
/// packed bit blobs. Unequal lengths ⇒ count every bit of the length delta as
/// differing (a shape divergence is a divergence).
pub(crate) fn hamming_bytes(a: &[u8], b: &[u8]) -> u64 {
    let common = a.len().min(b.len());
    let mut flips: u64 = 0;
    for i in 0..common {
        flips += u64::from((a[i] ^ b[i]).count_ones());
    }
    let extra = a.len().abs_diff(b.len());
    flips + (extra as u64) * 8
}

/// Maps the writer-facing `kind` value to the locked Pack 1
/// `source_type` partition-key vocabulary. Must stay in lockstep with
/// the CASE WHEN inlined in migration step 9
/// (`fathomdb-schema/src/lib.rs`); the drift-detection unit test in
/// this module's `tests` mod enforces that. Per
/// `dev/design/0.7.0-vector-quant-pack1.md` D3.
pub(crate) const VECTOR_COMMITTABLE_NODE_KIND_SOURCE_TYPES: [(&str, &str); 7] = [
    ("email", "email"),
    ("article", "article"),
    ("paper", "paper"),
    ("meeting", "meeting"),
    ("note", "note"),
    ("todo", "todo"),
    // Synthetic AC-013 test fixture; coerced so the 6-value HITL lock holds.
    ("doc", "article"),
];

pub(crate) fn resolve_builtin_source_type(kind: &str) -> Option<&'static str> {
    if kind == "edge_fact" {
        return Some("edge_fact");
    }
    VECTOR_COMMITTABLE_NODE_KIND_SOURCE_TYPES
        .iter()
        .find_map(|(candidate, source_type)| (*candidate == kind).then_some(*source_type))
}

pub(crate) fn kind_is_builtin_vector_committable(kind: &str) -> bool {
    resolve_builtin_source_type(kind).is_some()
}

pub(crate) fn resolve_source_type_on<'a>(
    conn: &Connection,
    kind: &'a str,
) -> Result<std::borrow::Cow<'a, str>, EngineError> {
    if let Some(builtin) = resolve_builtin_source_type(kind) {
        return Ok(std::borrow::Cow::Borrowed(builtin));
    }
    if kind == "edge_fact" {
        return Ok(std::borrow::Cow::Borrowed("edge_fact"));
    }
    let enrolled: bool = conn
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_kinds WHERE kind = ?1 AND kind <> 'edge_fact')",
        )
        .map_err(|_| EngineError::Storage)?
        .query_row([kind], |row| row.get(0))
        .map_err(|_| EngineError::Storage)?;
    if enrolled {
        Ok(std::borrow::Cow::Borrowed(kind))
    } else {
        Err(EngineError::Storage)
    }
}

pub(crate) fn kind_is_vector_committable_on(conn: &Connection, kind: &str) -> bool {
    resolve_source_type_on(conn, kind).is_ok()
}

impl Engine {
    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn write_vector_for_test(
        &self,
        kind: &str,
        text: &str,
    ) -> Result<WriteReceipt, EngineError> {
        let _operation = self.ensure_open()?;
        let embedder = self
            .runtime_embedder
            .as_ref()
            .and_then(Weak::upgrade)
            .ok_or(EngineError::EmbedderNotConfigured)?;

        let mut connection = self.connection.lock().map_err(|_| EngineError::Storage)?;
        let connection = connection.as_mut().ok_or(EngineError::Closing)?;
        if !kind_is_vector_indexed(connection, kind)? {
            return Err(EngineError::KindNotVectorIndexed);
        }

        let expected = default_profile_dimension(connection)?;
        let vector = embedder.embed(text).map_err(map_runtime_embedder_error)?;
        let actual = u32::try_from(vector.len()).unwrap_or(u32::MAX);
        if actual != expected {
            return Err(EngineError::EmbedderDimensionMismatch { expected, actual });
        }

        let cursor = self.next_cursor.load(Ordering::SeqCst).saturating_add(1);
        let source_type = resolve_source_type_on(connection, kind)?;
        let now_unix =
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;

        let pin_event = {
            let runtime = &self.projection_runtime.shared;
            let mut accumulator =
                runtime.mean_accumulator.lock().map_err(|_| EngineError::Storage)?;
            if let Some(acc) = accumulator.as_mut() {
                acc.add(&vector);
                if acc.count() >= mean::MEAN_VEC_PIN_THRESHOLD {
                    let mean = acc.materialize();
                    *accumulator = None;
                    Some(mean)
                } else {
                    None
                }
            } else {
                None
            }
        };

        let tx = connection.transaction().map_err(|_| EngineError::Storage)?;
        tx.execute(
            "INSERT INTO _fathomdb_vector_rows(rowid, kind, write_cursor) VALUES(?1, ?2, ?3)",
            params![cursor, kind, cursor],
        )
        .map_err(|_| EngineError::Storage)?;
        tx.execute(
            "INSERT INTO _fathomdb_vector_spans(vector_rowid,write_cursor,window_number,byte_start,byte_end,body_length) VALUES(?1,?1,0,0,NULL,?2)",
            params![cursor, text.len()],
        ).map_err(|_| EngineError::Storage)?;
        let scope: String = tx
            .query_row(
                "SELECT scope FROM canonical_nodes WHERE write_cursor = ?1
                 UNION ALL SELECT scope FROM canonical_edges WHERE write_cursor = ?1 LIMIT 1",
                [cursor as i64],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| EngineError::Storage)?
            .unwrap_or_default();
        let item = crate::packed_vector::PackedVecItem {
            rowid: cursor as i64,
            vector: &vector,
            lifecycle: 0,
            valid_from: i64::MIN,
            valid_until: i64::MAX,
            created_at: now_unix,
            status: "",
            attrs: &[],
        };
        crate::packed_vector::PackedVectorStore::upsert_batch_with_source_type_on_conn(
            &tx,
            &scope,
            kind,
            source_type.as_ref(),
            &[item],
        )
        .map_err(|_| EngineError::Storage)?;

        let mut emitted_event: Option<EmbedderEvent> = None;
        if let Some(mean_vec) = pin_event {
            let doc_count =
                crate::packed_vector::PackedVectorStore::set_mean_and_requantize_on_conn(
                    &tx,
                    Some(&mean_vec),
                )
                .map_err(|_| EngineError::Storage)? as u64;
            emitted_event = Some(EmbedderEvent::MeanVecPinned {
                dim: u32::try_from(mean_vec.len()).unwrap_or(u32::MAX),
                doc_count,
            });
        }

        tx.commit().map_err(|_| EngineError::Storage)?;

        if let Some(ev) = emitted_event {
            if let Ok(mut events) = self.projection_runtime.shared.pending_events.lock() {
                events.push(ev);
            }
        }

        self.next_cursor.store(cursor, Ordering::SeqCst);
        Ok(WriteReceipt { cursor, row_cursors: vec![cursor], dangling_edge_endpoints: 0 })
    }

    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn vector_row_count_for_test(&self) -> Result<u64, EngineError> {
        let _operation = self.ensure_open()?;
        let connection = self.connection.lock().map_err(|_| EngineError::Storage)?;
        let connection = connection.as_ref().ok_or(EngineError::Closing)?;
        connection
            .query_row("SELECT COUNT(*) FROM _fathomdb_vector_row_loc", [], |row| {
                row.get::<_, u64>(0)
            })
            .map_err(|_| EngineError::Storage)
    }

    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn has_vector_row_for_cursor_for_test(&self, cursor: u64) -> Result<bool, EngineError> {
        let _operation = self.ensure_open()?;
        let connection = self.connection.lock().map_err(|_| EngineError::Storage)?;
        let connection = connection.as_ref().ok_or(EngineError::Closing)?;
        connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_row_loc WHERE rowid = ?1)",
                [i64::try_from(cursor).map_err(|_| EngineError::Storage)?],
                |row| row.get::<_, bool>(0),
            )
            .map_err(|_| EngineError::Storage)
    }

    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn read_vector_blob_for_test(&self, rowid: i64) -> Result<Vec<u8>, EngineError> {
        let _operation = self.ensure_open()?;
        let connection = self.connection.lock().map_err(|_| EngineError::Storage)?;
        let connection = connection.as_ref().ok_or(EngineError::Closing)?;
        connection
            .query_row(
                "SELECT embedding FROM _fathomdb_vector_f32 WHERE rowid = ?1",
                [rowid],
                |row| row.get::<_, Vec<u8>>(0),
            )
            .map_err(|_| EngineError::Storage)
    }

    #[cfg(any(test, feature = "test-hooks"))]
    #[doc(hidden)]
    pub fn read_vector_bin_for_test(&self, rowid: i64) -> Result<Vec<u8>, EngineError> {
        let _operation = self.ensure_open()?;
        let connection = self.connection.lock().map_err(|_| EngineError::Storage)?;
        let connection = connection.as_ref().ok_or(EngineError::Closing)?;
        crate::packed_vector::PackedVectorStore::read_bin_for_rowid(connection, rowid)
            .map_err(|_| EngineError::Storage)?
            .ok_or(EngineError::Storage)
    }
}

pub(crate) fn vector_validity_bounds(from: Option<i64>, until: Option<i64>) -> (i64, i64) {
    match until {
        Some(i64::MIN) => (i64::MAX, i64::MIN),
        Some(end) => (from.unwrap_or(i64::MIN), end - 1),
        None => (from.unwrap_or(i64::MIN), i64::MAX),
    }
}

pub(crate) fn vector_eligibility_and_scope_for_cursor(
    conn: &Connection,
    cursor: i64,
) -> rusqlite::Result<(i64, i64, i64, String)> {
    let canonical: Option<(i64, Option<i64>, Option<i64>, String)> = conn.query_row(
        "SELECT (CASE WHEN superseded_at IS NULL THEN 0 ELSE 2 END) + (CASE WHEN state='active' THEN 0 ELSE 1 END),valid_from,valid_until,scope FROM canonical_nodes WHERE write_cursor=?1
         UNION ALL SELECT CASE WHEN superseded_at IS NULL THEN 0 ELSE 2 END,NULL,t_invalid,scope FROM canonical_edges WHERE write_cursor=?1 LIMIT 1",
        [cursor], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)),
    ).optional()?;
    let (lifecycle, from, until, scope) = canonical.unwrap_or((0, None, None, String::new()));
    let (from, until) = vector_validity_bounds(from, until);
    Ok((lifecycle, from, until, scope))
}

/// Read the persisted `_fathomdb_embedder_profiles.vector_retention` mode for the
/// `'default'` profile. Treats an absent `'default'` row as `AllRevisions` and fails
/// closed with `rusqlite::Error::InvalidQuery` on any unknown stored string.
pub(crate) fn vector_retention_mode_on_conn(
    conn: &Connection,
) -> rusqlite::Result<crate::VectorRetentionMode> {
    let raw: Option<String> = conn
        .prepare_cached(
            "SELECT vector_retention FROM _fathomdb_embedder_profiles WHERE profile = 'default'",
        )?
        .query_row([], |r| r.get(0))
        .optional()?;
    match raw.as_deref() {
        None => Ok(crate::VectorRetentionMode::AllRevisions),
        Some(tag) => crate::VectorRetentionMode::parse(tag).ok_or(rusqlite::Error::InvalidQuery),
    }
}

/// Shared `ActiveOnly && superseded` predicate (`ADR-0.8.40 #116`).
/// Short-circuits on `superseded_at_is_some == false` with zero SQL overhead.
pub(crate) fn is_active_only_superseded(
    conn: &Connection,
    superseded_at_is_some: bool,
) -> rusqlite::Result<bool> {
    if !superseded_at_is_some {
        return Ok(false);
    }
    Ok(vector_retention_mode_on_conn(conn)? == crate::VectorRetentionMode::ActiveOnly)
}

/// If the store is `ActiveOnly` and `cursor` owns a superseded row in `canonical_nodes`
/// or `canonical_edges`, returns `Some((scope, vector_kind))` (where edges map to
/// `"edge_fact"`). Returns `None` otherwise.
pub(crate) fn active_only_superseded_owner_for_cursor(
    conn: &Connection,
    cursor: u64,
) -> rusqlite::Result<Option<(String, String)>> {
    if vector_retention_mode_on_conn(conn)? != crate::VectorRetentionMode::ActiveOnly {
        return Ok(None);
    }
    let cursor_i64 = i64::try_from(cursor).map_err(|_| rusqlite::Error::InvalidQuery)?;
    let owner: Option<(String, String)> = conn
        .prepare_cached(
            "SELECT scope, kind FROM canonical_nodes \
             WHERE write_cursor = ?1 AND superseded_at IS NOT NULL \
             UNION ALL \
             SELECT scope, 'edge_fact' FROM canonical_edges \
             WHERE write_cursor = ?1 AND superseded_at IS NOT NULL \
             LIMIT 1",
        )?
        .query_row([cursor_i64], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    Ok(owner)
}

/// Refresh Path A vector eligibility for `cursor` after a canonical lifecycle or
/// supersession update. Under `VectorRetentionMode::ActiveOnly`, superseding a row
/// (`(lc & 2) != 0`) retires its Path A vector slots inline under
/// `PRAGMA secure_delete = ON`, verifies the 4-table physical tuple is empty
/// (failing closed on partial residue), and writes `_fathomdb_projection_terminal =
/// 'up_to_date'` if no terminal exists yet.
///
/// Returns `Some((scope, vector_kind))` whenever `_fathomdb_vector_rows` or
/// `_fathomdb_projection_terminal` changed under `ActiveOnly` so callers under
/// `VisibilityCoalescingGuard` can emit `delta_global_struct` + `vector_ready:{kind}`
/// + `vector_ready_all`.
pub(crate) fn refresh_vector_eligibility_for_cursor(
    conn: &Connection,
    cursor: i64,
) -> rusqlite::Result<Option<(String, String)>> {
    let (lifecycle, from, until, scope) = vector_eligibility_and_scope_for_cursor(conn, cursor)?;
    let lc = u8::try_from(lifecycle).map_err(|_| rusqlite::Error::InvalidQuery)?;
    if (lc & 2) != 0
        && vector_retention_mode_on_conn(conn)? == crate::VectorRetentionMode::ActiveOnly
    {
        let rows: Vec<(i64, String)> = conn
            .prepare_cached("SELECT rowid, kind FROM _fathomdb_vector_rows WHERE write_cursor=?1")?
            .query_map([cursor], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let retired_kind = rows.first().map(|(_, k)| k.clone());
        let ids: Vec<i64> = rows.into_iter().map(|(id, _)| id).collect();
        let retired_any = !ids.is_empty();
        if retired_any {
            crate::packed_vector::PackedVectorStore::delete_rowids_batch_by_conn(conn, &ids)
                .map_err(map_packed_err_to_sqlite)?;
            conn.prepare_cached("DELETE FROM _fathomdb_vector_rows WHERE write_cursor = ?1")?
                .execute([cursor])?;
        }
        let cursor_u64 = u64::try_from(cursor).map_err(|_| rusqlite::Error::InvalidQuery)?;
        if !crate::projection_commit::projection_physical_tuple_is_empty(conn, cursor_u64)? {
            return Err(crate::projection_commit::projection_tuple_corruption());
        }
        let mut terminal_written = false;
        if crate::projection_commit::terminal_state_for_cursor(conn, cursor_u64)?.is_none() {
            crate::projection_commit::record_projection_terminal(
                conn,
                cursor_u64,
                "up_to_date",
                crate::ProjectionTerminalOwnerKind::Canonical,
            )?;
            terminal_written = true;
        }
        if retired_any || terminal_written {
            let resolved_kind = match retired_kind {
                Some(k) => k,
                None => conn
                    .prepare_cached(
                        "SELECT kind FROM canonical_nodes WHERE write_cursor = ?1 \
                         UNION ALL \
                         SELECT 'edge_fact' FROM canonical_edges WHERE write_cursor = ?1 \
                         LIMIT 1",
                    )?
                    .query_row([cursor], |r| r.get::<_, String>(0))
                    .optional()?
                    .unwrap_or_else(|| "node".to_string()),
            };
            return Ok(Some((scope, resolved_kind)));
        }
        return Ok(None);
    }

    let ids = conn
        .prepare_cached("SELECT rowid FROM _fathomdb_vector_rows WHERE write_cursor=?1")?
        .query_map([cursor], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for id in ids {
        match crate::packed_vector::PackedVectorStore::update_eligibility_for_rowid_on_conn(
            conn, id, lc, from, until,
        ) {
            Ok(()) | Err(crate::packed_vector::PackedVecError::NotFound(_)) => {}
            Err(err) => return Err(map_packed_err_to_sqlite(err)),
        }
    }
    Ok(None)
}

/// Chunk-batched Path A vector eligibility update across promoted canonical node
/// cursors (`lifecycle_blob` + `valid_from_blob` + `valid_until_blob` +
/// `active_head_count`), reading canonical node state via `json_each` and writing
/// each affected `_fathomdb_vector_chunks` row at most once.
pub(crate) fn refresh_vector_eligibility_batch_on_conn(
    conn: &Connection,
    cursors: &[i64],
) -> rusqlite::Result<usize> {
    if cursors.is_empty() {
        return Ok(0);
    }
    let mut unique = cursors.to_vec();
    unique.sort_unstable();
    unique.dedup();
    let mut entries: Vec<(i64, u8, i64, i64)> = Vec::new();
    for chunk in unique.chunks(4096) {
        let encoded = serde_json::to_string(chunk).map_err(|_| rusqlite::Error::InvalidQuery)?;
        let mut stmt = conn.prepare_cached(
            "SELECT vr.rowid, \
                    (CASE WHEN cn.superseded_at IS NULL THEN 0 ELSE 2 END) \
                      + (CASE WHEN cn.state = 'active' THEN 0 ELSE 1 END), \
                    cn.valid_from, cn.valid_until \
             FROM _fathomdb_vector_rows vr \
             JOIN canonical_nodes cn ON cn.write_cursor = vr.write_cursor \
             WHERE vr.write_cursor IN (SELECT value FROM json_each(?1))",
        )?;
        let mapped = stmt
            .query_map([&encoded], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (rowid, lifecycle, vf, vu) in mapped {
            let lc = u8::try_from(lifecycle).map_err(|_| rusqlite::Error::InvalidQuery)?;
            let (from, until) = vector_validity_bounds(vf, vu);
            entries.push((rowid, lc, from, until));
        }
    }
    if entries.is_empty() {
        return Ok(0);
    }
    crate::packed_vector::PackedVectorStore::update_eligibility_for_rowids_batch_on_conn(
        conn, &entries,
    )
    .map_err(map_packed_err_to_sqlite)
}

#[cfg(test)]
pub(crate) use tests::slice70_mapping_fixture;

#[cfg(test)]
mod tests {
    use super::*;
    pub(crate) fn slice70_mapping_fixture(with_attribute: bool) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        fathomdb_schema::migrate(&conn).unwrap();
        conn.execute(
            "INSERT INTO _fathomdb_embedder_profiles(profile, name, revision, dimension)
             VALUES('default', 'test-emb', 'rev-1', 8)",
            [],
        )
        .unwrap();
        if with_attribute {
            conn.execute(
                "INSERT INTO _fathomdb_projection_registry(name,roles) VALUES('owner','filterable')",
                [],
            )
            .unwrap();
        }
        let vec_data = [1.0f32; 8];
        for id in [101i64, 102] {
            conn.execute("INSERT INTO _fathomdb_vector_rows VALUES(?1,'doc',10)", [id]).unwrap();
            crate::packed_vector::PackedVectorStore::upsert_batch_with_source_type_on_conn(
                &conn,
                "",
                "doc",
                "article",
                &[crate::packed_vector::PackedVecItem {
                    rowid: id,
                    vector: &vec_data,
                    lifecycle: 0,
                    valid_from: i64::MIN,
                    valid_until: i64::MAX,
                    created_at: 0,
                    status: "",
                    attrs: &[],
                }],
            )
            .unwrap();
        }
        conn
    }
}

#[cfg(test)]
#[test]
fn slice70_record_erasure_removes_all_mapped_vector_ids() {
    let conn = slice70_mapping_fixture(false);
    erase_row_projections(&conn, 10).unwrap();
    assert_eq!(
        conn.query_row("SELECT count(*) FROM _fathomdb_vector_row_loc", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        conn.query_row("SELECT count(*) FROM _fathomdb_vector_f32", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        conn.query_row("SELECT count(*) FROM _fathomdb_vector_chunks", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        conn.query_row("SELECT count(*) FROM _fathomdb_vector_rows", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[cfg(test)]
#[test]
fn slice70_attribute_refresh_uses_record_mapping() {
    let conn = slice70_mapping_fixture(true);
    refresh_vector_attr_values_for_row(&conn, 10, r#"{"owner":"alice"}"#, None).unwrap();
    let filter = crate::packed_vector::PackedSearchFilter {
        attr_predicates: &[crate::packed_vector::PackedAttrPredicate::eq("owner", "\u{1}alice")],
        include_out_of_window: true,
        include_inactive: true,
        include_superseded: true,
        ..Default::default()
    };
    let hits = crate::packed_vector::PackedVectorStore::search_filtered_with_explain(
        &conn,
        &filter,
        &[1.0f32; 8],
        10,
        10,
        false,
    )
    .unwrap();
    let mut ids: Vec<i64> = hits.into_iter().map(|h| h.rowid).collect();
    ids.sort();
    assert_eq!(ids, vec![101, 102]);
}

#[cfg(test)]
#[test]
fn slice70_attribute_backfill_uses_record_mapping() {
    let conn = slice70_mapping_fixture(false);
    conn.execute(
        "INSERT INTO _fathomdb_projection_registry(name,roles) VALUES('owner','filterable')",
        [],
    )
    .unwrap();
    conn.execute("INSERT INTO canonical_nodes(write_cursor,kind,body,state,superseded_at) VALUES(10,'doc',?1,'deleted',11)", [r#"{"owner":"alice"}"#]).unwrap();
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM canonical_attributes", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );

    assert!(reconcile_vector_attr_columns(&conn, 8).unwrap());
    let filter = crate::packed_vector::PackedSearchFilter {
        attr_predicates: &[crate::packed_vector::PackedAttrPredicate::eq("owner", "\u{1}alice")],
        include_out_of_window: true,
        include_inactive: true,
        include_superseded: true,
        ..Default::default()
    };
    let hits = crate::packed_vector::PackedVectorStore::search_filtered_with_explain(
        &conn,
        &filter,
        &[1.0f32; 8],
        10,
        10,
        false,
    )
    .unwrap();
    let mut ids: Vec<i64> = hits.into_iter().map(|h| h.rowid).collect();
    ids.sort();
    assert_eq!(ids, vec![101, 102]);
}

pub(crate) fn vector_ids_for_cursor(conn: &Connection, cursor: i64) -> rusqlite::Result<Vec<i64>> {
    conn.prepare_cached("SELECT rowid FROM _fathomdb_vector_rows WHERE write_cursor=?1")?
        .query_map([cursor], |r| r.get(0))?
        .collect()
}

pub(crate) fn delete_vector_record_rows(conn: &Connection, cursor: i64) -> rusqlite::Result<usize> {
    // A missing head mapping loses ownership evidence. Refuse rather than
    // claim complete erasure or delete an ID that may belong to another record.
    let unmapped_head: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM _fathomdb_vector_row_loc WHERE rowid=?1) AND NOT EXISTS(SELECT 1 FROM _fathomdb_vector_rows WHERE rowid=?1)",
        [cursor], |r| r.get(0),
    )?;
    if unmapped_head {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let mut count = 0;
    for id in vector_ids_for_cursor(conn, cursor)? {
        count += delete_vector_partition_row(conn, id)?;
    }
    Ok(count)
}

pub(crate) fn delete_vector_record_rows_batch(
    conn: &Connection,
    cursors: &[i64],
) -> rusqlite::Result<usize> {
    if cursors.is_empty() {
        return Ok(0);
    }
    if cursors.len() == 1 {
        return delete_vector_record_rows(conn, cursors[0]);
    }
    let encoded = serde_json::to_string(cursors).map_err(|_| rusqlite::Error::InvalidQuery)?;
    let unmapped_head: bool = conn.query_row(
        "SELECT EXISTS(\
            SELECT 1 FROM _fathomdb_vector_row_loc vrl \
            WHERE vrl.rowid IN (SELECT value FROM json_each(?1)) \
              AND NOT EXISTS(SELECT 1 FROM _fathomdb_vector_rows vr WHERE vr.rowid = vrl.rowid)\
         )",
        [&encoded],
        |r| r.get(0),
    )?;
    if unmapped_head {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let vector_ids: Vec<i64> = {
        let mut stmt = conn.prepare_cached(
            "SELECT rowid FROM _fathomdb_vector_rows WHERE write_cursor IN (SELECT value FROM json_each(?1))",
        )?;
        let rows = stmt.query_map([&encoded], |r| r.get(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    if vector_ids.is_empty() {
        return Ok(0);
    }
    crate::packed_vector::PackedVectorStore::delete_rowids_batch_by_conn(conn, &vector_ids)
        .map_err(map_packed_err_to_sqlite)
}

#[cfg(test)]
#[test]
fn slice70_inclusive_bounds_match_nullable_reference() {
    let strategy = (
        proptest::option::of(proptest::prelude::any::<i64>()),
        proptest::option::of(proptest::prelude::any::<i64>()),
        proptest::prelude::any::<i64>(),
    );
    proptest::test_runner::TestRunner::default()
        .run(&strategy, |(from, until, now)| {
            let (lower, upper) = vector_validity_bounds(from, until);
            let expected =
                from.is_none_or(|start| start <= now) && until.is_none_or(|end| end > now);
            if (lower <= now && upper >= now) == expected {
                Ok(())
            } else {
                Err(proptest::test_runner::TestCaseError::fail(
                    "inclusive bounds differ from nullable canonical predicate",
                ))
            }
        })
        .unwrap();
}

#[cfg(test)]
#[test]
fn slice70_mapped_lifecycle_rollback_and_recenter_preserve_metadata() {
    let mut conn = slice70_mapping_fixture(false);
    conn.execute("INSERT INTO canonical_nodes(write_cursor,kind,body,state,valid_from,valid_until) VALUES(10,'doc','body','active',5,20)",[]).unwrap();
    refresh_vector_eligibility_for_cursor(&conn, 10).unwrap();
    {
        let tx = conn.transaction().unwrap();
        tx.execute(
            "UPDATE canonical_nodes SET state='deleted',superseded_at=50 WHERE write_cursor=10",
            [],
        )
        .unwrap();
        refresh_vector_eligibility_for_cursor(&tx, 10).unwrap();
        let active_only =
            crate::packed_vector::PackedSearchFilter { edge_now: 10, ..Default::default() };
        assert!(crate::packed_vector::PackedVectorStore::search_filtered_with_explain(
            &tx,
            &active_only,
            &[1.0f32; 8],
            10,
            10,
            false,
        )
        .unwrap()
        .is_empty());
        tx.rollback().unwrap();
    }
    let tx = conn.transaction().unwrap();
    let rows = vec![(101, encode_vector_blob(&[1.0; 8])), (102, encode_vector_blob(&[1.0; 8]))];
    crate::mean::run_pin_and_requantize_pass(&tx, &rows, &[0.1; 8]).unwrap();
    for id in [101, 102] {
        let emb: Vec<u8> = tx
            .query_row("SELECT embedding FROM _fathomdb_vector_f32 WHERE rowid=?1", [id], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(emb, encode_vector_blob(&[1.0; 8]));
    }
    let in_window = crate::packed_vector::PackedSearchFilter { edge_now: 10, ..Default::default() };
    assert_eq!(
        crate::packed_vector::PackedVectorStore::search_filtered_with_explain(
            &tx,
            &in_window,
            &[1.0f32; 8],
            10,
            10,
            false,
        )
        .unwrap()
        .len(),
        2
    );
    assert_eq!(
        tx.query_row("SELECT state FROM canonical_nodes WHERE write_cursor=10", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "active"
    );
    tx.rollback().unwrap();
}

#[cfg(test)]
#[test]
fn slice70_erasure_does_not_delete_another_records_vector_id() {
    let conn = slice70_mapping_fixture(false);
    conn.execute("UPDATE _fathomdb_vector_rows SET write_cursor=20 WHERE rowid=101", []).unwrap();
    assert_eq!(delete_vector_record_rows(&conn, 101).unwrap(), 0);
    erase_row_projections(&conn, 10).unwrap();
    let ids = conn
        .prepare("SELECT rowid FROM _fathomdb_vector_row_loc")
        .unwrap()
        .query_map([], |r| r.get::<_, i64>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(ids, [101]);
}

#[cfg(test)]
#[test]
fn code1_reconcile_is_zero_write_noop_with_numeric_and_unpopulated_filterable_keys() {
    let mut conn = slice70_mapping_fixture(false);
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS _fathomdb_open_state(key TEXT PRIMARY KEY, value TEXT NOT NULL);",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO _fathomdb_projection_registry(name,roles,entity_class) VALUES('parent_id','filterable','node')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO _fathomdb_projection_registry(name,roles,entity_class) VALUES('seq','filterable','node')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO _fathomdb_projection_registry(name,roles,entity_class) VALUES('unused_tag','filterable','node')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO canonical_nodes(write_cursor,kind,body,state,properties) VALUES(10,'doc','body','active','{\"parent_id\":\"doc-1\",\"seq\":42}')",
        [],
    )
    .unwrap();

    // Initial reconcile backfills `parent_id` (skipping numeric `seq` and unpopulated `unused_tag`)
    // and persists the durable spec digest.
    assert!(reconcile_vector_attr_columns(&conn, 8).unwrap());
    let stored_digest: String = conn
        .query_row(
            "SELECT value FROM _fathomdb_open_state WHERE key = ?1",
            [VECTOR_ATTR_DIGEST_KEY],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stored_digest.len(), 64);

    // Install an Inspector-equivalent authorizer denying all writes to `_fathomdb_vector_*`:
    // subsequent reconcile MUST return Ok(false) with zero vector writes.
    let _ = conn.authorizer(Some(|ctx: rusqlite::hooks::AuthContext<'_>| {
        let denied = matches!(
            ctx.action,
            rusqlite::hooks::AuthAction::Insert { table_name }
                | rusqlite::hooks::AuthAction::Update { table_name, .. }
                | rusqlite::hooks::AuthAction::Delete { table_name }
                if table_name.starts_with("_fathomdb_vector_")
        );
        if denied {
            rusqlite::hooks::Authorization::Deny
        } else {
            rusqlite::hooks::Authorization::Allow
        }
    }));
    assert!(!reconcile_vector_attr_columns(&conn, 8).unwrap());
}

#[cfg(test)]
#[test]
fn s20_backfill_node_vector_attrs_is_o_chunks_and_prunes_all_none() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let mut conn = Connection::open_in_memory().unwrap();
    fathomdb_schema::migrate(&conn).unwrap();
    conn.execute(
        "INSERT INTO _fathomdb_embedder_profiles(profile, name, revision, dimension, chunk_rows)
         VALUES('default', 'test-emb', 'rev-1', 8, 16)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO _fathomdb_projection_registry(name,roles,entity_class) VALUES('owner','filterable','node')",
        [],
    )
    .unwrap();

    // Seed 32 rows across 2 chunks (16 rows/chunk) with an obsolete attr key `stale` and new `owner`.
    let vec_data = [1.0f32; 8];
    let mut items = Vec::new();
    for id in 1..=32_i64 {
        conn.execute(
            "INSERT INTO canonical_nodes(write_cursor,kind,body,state,properties) VALUES(?1,'doc','body','active',?2)",
            rusqlite::params![id, format!(r#"{{"owner":"u{id}"}}"#)],
        )
        .unwrap();
        conn.execute("INSERT INTO _fathomdb_vector_rows VALUES(?1,'doc',?1)", [id]).unwrap();
        items.push(crate::packed_vector::PackedVecItem {
            rowid: id,
            vector: &vec_data,
            lifecycle: 0,
            valid_from: i64::MIN,
            valid_until: i64::MAX,
            created_at: 0,
            status: "",
            attrs: &[("stale", "s:old")],
        });
    }
    crate::packed_vector::PackedVectorStore::upsert_batch_with_source_type_on_conn(
        &conn, "", "doc", "article", &items,
    )
    .unwrap();

    let chunk_attr_writes = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&chunk_attr_writes);
    let _ = conn.update_hook(Some(move |_action, _db: &str, table: &str, _rowid| {
        if table == "_fathomdb_vector_chunk_attrs" {
            counter.fetch_add(1, Ordering::Relaxed);
        }
    }));

    let updated = backfill_node_vector_attrs(&conn, true).unwrap();
    assert_eq!(updated, 32);
    // 2 chunks x (1 upsert for `owner` + 1 delete for pruned all-None `stale`) = 4 writes,
    // strictly O(chunks) instead of O(rows) (= 64+ writes).
    let writes = chunk_attr_writes.load(Ordering::Relaxed);
    assert!(
        writes <= 4,
        "expected O(chunks) <= 4 attr table mutations for 32 rows in 2 chunks, observed {writes}"
    );
    let stale_rows: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM _fathomdb_vector_chunk_attrs WHERE attr_key = 'stale'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stale_rows, 0, "all-None stale attr rows must be pruned");
    crate::packed_vector::PackedVectorStore::verify_integrity(&conn).unwrap();
    #[cfg(feature = "operator")]
    {
        let mut stmt =
            conn.prepare("SELECT chunk_id FROM _fathomdb_vector_chunks ORDER BY chunk_id").unwrap();
        let cids: Vec<i64> =
            stmt.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
        assert_eq!(cids.len(), 2);
        for cid in cids {
            crate::packed_vector::PackedVectorStore::verify_single_chunk_on_conn(&conn, cid)
                .unwrap();
        }
    }
}
