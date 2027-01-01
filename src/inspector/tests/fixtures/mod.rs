use fathomdb_engine::{
    configure_runtime, EmbedderChoice, Engine, EngineConfig, InitialState, PreparedWrite,
    ProjectionFts, ProjectionRole, ProjectionSpec, ProjectionVector, PropertyEntityClass,
    RuntimeSqliteMode, SourceId, WriteProvenanceV1,
};
use std::path::{Path, PathBuf};

#[allow(clippy::too_many_arguments)]
#[allow(dead_code)]
pub(crate) fn node_with(
    kind: &str,
    logical_id: Option<&str>,
    body: &str,
    source_id: &str,
    state: InitialState,
    reason: Option<&str>,
    valid_from: Option<i64>,
    valid_until: Option<i64>,
) -> PreparedWrite {
    PreparedWrite::Node {
        kind: kind.into(),
        body: body.into(),
        source_id: SourceId::new(source_id).unwrap(),
        logical_id: logical_id.map(str::to_string),
        state,
        reason: reason.map(str::to_string),
        valid_from,
        valid_until,
        properties: None,
    }
}

pub(crate) fn node(id: &str, body: &str) -> PreparedWrite {
    node_with("document", Some(id), body, "fixture:source", InitialState::Active, None, None, None)
}

#[allow(clippy::too_many_arguments)]
#[allow(dead_code)]
pub(crate) fn edge_with(
    kind: &str,
    from: &str,
    to: &str,
    source_id: &str,
    logical_id: Option<&str>,
    body: Option<String>,
    t_valid: Option<i64>,
    t_invalid: Option<i64>,
    confidence: Option<f64>,
    extractor_model_id: Option<String>,
    temporal_fallback: Option<bool>,
) -> PreparedWrite {
    PreparedWrite::Edge {
        kind: kind.into(),
        from: from.into(),
        to: to.into(),
        source_id: SourceId::new(source_id).unwrap(),
        logical_id: logical_id.map(str::to_string),
        body,
        t_valid,
        t_invalid,
        confidence,
        extractor_model_id,
        temporal_fallback,
        properties: None,
    }
}

#[allow(dead_code)]
pub(crate) fn edge(
    kind: &str,
    from: &str,
    to: &str,
    source_id: &str,
    logical_id: Option<&str>,
    body: Option<String>,
) -> PreparedWrite {
    edge_with(kind, from, to, source_id, logical_id, body, None, None, None, None, None)
}

#[allow(dead_code)]
pub(crate) fn provenanced_node(
    logical_id: Option<&str>,
    body: &str,
    source_id: &str,
    valid_until: Option<i64>,
    provenance: WriteProvenanceV1,
) -> PreparedWrite {
    PreparedWrite::ProvenancedNode(fathomdb_engine::ProvenancedNodeV1 {
        kind: "document".into(),
        body: body.into(),
        source_id: SourceId::new(source_id).unwrap(),
        logical_id: logical_id.map(str::to_string),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until,
        properties: None,
        provenance,
    })
}

#[allow(clippy::too_many_arguments)]
#[allow(dead_code)]
pub(crate) fn provenanced_edge(
    kind: &str,
    from: &str,
    to: &str,
    source_id: &str,
    logical_id: Option<&str>,
    body: Option<String>,
    confidence: Option<f64>,
    extractor_model_id: Option<String>,
    temporal_fallback: Option<bool>,
    provenance: WriteProvenanceV1,
) -> PreparedWrite {
    PreparedWrite::ProvenancedEdge(fathomdb_engine::ProvenancedEdgeV1 {
        kind: kind.into(),
        from: from.into(),
        to: to.into(),
        source_id: SourceId::new(source_id).unwrap(),
        logical_id: logical_id.map(str::to_string),
        body,
        t_valid: None,
        t_invalid: None,
        confidence,
        extractor_model_id,
        temporal_fallback,
        properties: None,
        provenance,
    })
}

#[allow(dead_code)]
pub(crate) fn projection_vector(embedder: Option<String>) -> ProjectionVector {
    ProjectionVector { embedder, dense_readiness: None, kinds: None }
}

#[allow(dead_code)]
pub(crate) fn projection_spec(
    name: &str,
    roles: &[ProjectionRole],
    fts: Option<ProjectionFts>,
    vector: Option<ProjectionVector>,
    source: Option<Vec<String>>,
) -> ProjectionSpec {
    ProjectionSpec {
        name: name.into(),
        roles: roles.iter().copied().collect(),
        fts,
        vector,
        source,
        entity_class: PropertyEntityClass::Node,
    }
}
pub(crate) fn database(dir: &Path) -> PathBuf {
    configure_runtime(RuntimeSqliteMode::Diagnostics).unwrap();
    let path = dir.join("fixture.sqlite");
    let opened =
        Engine::open_with_choice_and_config(&path, EmbedderChoice::None, EngineConfig::default())
            .unwrap();
    opened.engine.write(&[node("alpha", "original text"), node("beta", "original text")]).unwrap();
    opened.engine.close().unwrap();
    drop(opened);
    path
}

pub(crate) fn add_related(path: &Path) {
    use fathomdb_engine::{
        ArtifactRevisionId, CanonicalHash, SourceLocator, SourceRevisionId, SourceVersionId,
    };
    use sha2::{Digest, Sha256};
    let source = r#"{"title":"source-title","text":"source body"}"#;
    let digest: String =
        Sha256::digest(source.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let make = |id: &str, body: &str, provenance| {
        provenanced_node(Some(id), body, "fixture:canonical", None, provenance)
    };
    let opened = Engine::open_with_choice(path, EmbedderChoice::None).unwrap();
    opened
        .engine
        .configure_projections(
            &[projection_spec("title", &[ProjectionRole::Filterable], None, None, None)],
            &[],
        )
        .unwrap();
    opened
        .engine
        .write(&[
            make(
                "source",
                source,
                WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("source-r1").unwrap(),
                    SourceVersionId::new("source-v1").unwrap(),
                ),
            ),
            make(
                "derived",
                r#"{"title":"derived-title","text":"derived body"}"#,
                WriteProvenanceV1::derived(
                    ArtifactRevisionId::new("derived-r1").unwrap(),
                    SourceVersionId::new("source-v1").unwrap(),
                    SourceRevisionId::new("source-r1").unwrap(),
                    SourceLocator::whole_body(),
                    CanonicalHash::sha256(digest).unwrap(),
                ),
            ),
        ])
        .unwrap();
    opened.engine.close().unwrap();
}

pub(crate) fn add_erasure_cases(path: &Path) {
    add_related(path);
    let opened = Engine::open_with_choice(path, EmbedderChoice::None).unwrap();
    opened
        .engine
        .write(&[
            node("alpha", "new retained revision"),
            node_with(
                "document",
                Some("pending"),
                "pending retained body",
                "fixture:pending",
                InitialState::Pending,
                Some("fixture state"),
                None,
                None,
            ),
        ])
        .unwrap();
    opened
        .engine
        .register_source_dependency(
            fathomdb_engine::SourceDependencyRegistrationV1::new(
                "fixture-dependency",
                "source-r1",
                "derived-r1",
            )
            .unwrap(),
        )
        .unwrap();
    opened.engine.transition("source", fathomdb_engine::LifecycleState::Deleted, None).unwrap();
    let sink = path.parent().unwrap().join("unavailable-telemetry.jsonl");
    opened.engine.enable_telemetry(sink.to_str().unwrap()).unwrap();
    std::fs::remove_file(&sink).unwrap();
    std::fs::create_dir(&sink).unwrap();
    let result = opened.engine.purge("source");
    assert!(
        matches!(result,Err(fathomdb_engine::EngineError::ErasureIncomplete{ref stage,..}) if stage=="telemetry_redaction")
    );
    opened.engine.close().unwrap();
}

#[allow(dead_code)]
pub(crate) fn add_scale(path: &Path) {
    let opened = Engine::open_with_choice(path, EmbedderChoice::None).unwrap();
    opened
        .engine
        .write(&[PreparedWrite::AdminSchema {
            name: "scale-events".into(),
            kind: "append_only_log".into(),
            schema_json: r#"{"type":"object"}"#.into(),
            retention_json: "{}".into(),
        }])
        .unwrap();
    for batch in 0..100 {
        let writes = (batch * 1000..(batch + 1) * 1000)
            .map(|n| {
                node(
                    &format!("scale-{n}"),
                    &format!(r#"{{"sequence":{n},"title":"scale title","optional":null}}"#),
                )
            })
            .collect::<Vec<_>>();
        opened.engine.write(&writes).unwrap();
        if batch % 10 == 9 {
            eprintln!("scale canonical rows: {}", (batch + 1) * 1000);
        }
    }
    for batch in 0..100 {
        let writes = (batch * 1000..(batch + 1) * 1000)
            .map(|n| PreparedWrite::OpStore {
                collection: "scale-events".into(),
                record_key: format!("repeated-{}", n % 3),
                schema_id: None,
                body: format!(r#"{{"sequence":{n}}}"#),
            })
            .collect::<Vec<_>>();
        opened.engine.write(&writes).unwrap();
        if batch % 10 == 9 {
            eprintln!("scale retained mutations: {}", (batch + 1) * 1000);
        }
    }
    for batch in 0..10 {
        let writes = (batch * 1000..(batch + 1) * 1000)
            .map(|n| {
                edge(
                    "scale-incident",
                    "alpha",
                    &format!("scale-{n}"),
                    "fixture:scale",
                    Some(&format!("scale-edge-{n}")),
                    Some("incident edge".into()),
                )
            })
            .collect::<Vec<_>>();
        opened.engine.write(&writes).unwrap();
    }
    let body =
        serde_json::json!({"large":"é🦀".repeat(1_800_000),"integer":9007199254740993123_u64})
            .to_string();
    assert!(body.len() >= 10 * 1024 * 1024);
    opened.engine.write(&[node("scale-large", &body)]).unwrap();
    opened.engine.close().unwrap();
}

#[allow(dead_code)]
pub(crate) fn add_nullable(path: &Path) {
    let opened = Engine::open_with_choice(path, EmbedderChoice::None).unwrap();
    let writes = [("null-edge", None), ("empty-edge", Some(String::new()))]
        .map(|(id, body)| edge("nullable", "alpha", "beta", "fixture:nullable", Some(id), body));
    opened.engine.write(&writes).unwrap();
    opened.engine.close().unwrap();
}

#[allow(dead_code)]
pub(crate) fn add_metadata(path: &Path) {
    let opened = Engine::open_with_choice(path, EmbedderChoice::None).unwrap();
    let reason = "retained reason é🦀".repeat(20000);
    opened
        .engine
        .write(&[
            node_with(
                "document",
                Some("metadata"),
                "metadata fixture body",
                "fixture:metadata",
                InitialState::Pending,
                Some(&reason),
                Some(1),
                None,
            ),
            edge_with(
                "precision",
                "alpha",
                "beta",
                "fixture:metadata",
                Some("metadata-edge"),
                None,
                None,
                None,
                Some(0.12345678901234566),
                Some(String::new()),
                Some(true),
            ),
        ])
        .unwrap();
    opened.engine.close().unwrap();
}

#[allow(dead_code)]
pub(crate) fn add_catalog_cap_cases(path: &Path) {
    let opened = Engine::open_with_choice(path, EmbedderChoice::None).unwrap();
    opened
        .engine
        .configure_projections(
            &[projection_spec("title", &[ProjectionRole::Searchable], None, None, None)],
            &[],
        )
        .unwrap();
    let mut schemas = (0..200)
        .map(|n| PreparedWrite::AdminSchema {
            name: format!("catalog-state-{n:03}"),
            kind: "latest_state".into(),
            schema_json: r#"{"type":"object"}"#.into(),
            retention_json: "{}".into(),
        })
        .collect::<Vec<_>>();
    for (name, kind) in [
        (format!("0000-{}", "🦀".repeat(5000)), "latest_state"),
        ("zz-current".into(), "latest_state"),
        ("zz-events".into(), "append_only_log"),
    ] {
        schemas.push(PreparedWrite::AdminSchema {
            name,
            kind: kind.into(),
            schema_json: r#"{"type":"object"}"#.into(),
            retention_json: "{}".into(),
        });
    }
    opened.engine.write(&schemas).unwrap();
    for collection in ["zz-current", "zz-events"] {
        for n in [1, 2] {
            opened
                .engine
                .write(&[PreparedWrite::OpStore {
                    collection: collection.into(),
                    record_key: "shared-key".into(),
                    schema_id: None,
                    body: format!("{{\"n\":{n}}}"),
                }])
                .unwrap();
        }
    }
    opened.engine.close().unwrap();
}

#[allow(dead_code)]
pub(crate) fn add_many_related(path: &Path) {
    use fathomdb_engine::{
        ArtifactRevisionId, CanonicalHash, SourceLocator, SourceRevisionId, SourceVersionId,
    };
    use sha2::{Digest, Sha256};
    add_related(path);
    let digest: String =
        Sha256::digest(r#"{"title":"source-title","text":"source body"}"#.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
    let opened = Engine::open_with_choice(path, EmbedderChoice::None).unwrap();
    opened
        .engine
        .write(&[provenanced_node(
            Some("derived"),
            r#"{"title":"new-derived-title","text":"second derived body"}"#,
            "fixture:canonical",
            None,
            WriteProvenanceV1::derived(
                ArtifactRevisionId::new("derived-r2").unwrap(),
                SourceVersionId::new("source-v1").unwrap(),
                SourceRevisionId::new("source-r1").unwrap(),
                SourceLocator::whole_body(),
                CanonicalHash::sha256(digest).unwrap(),
            ),
        )])
        .unwrap();
    opened.engine.close().unwrap();
}

#[allow(dead_code)]
pub(crate) fn add_chunked(path: &Path) {
    let opened = Engine::open_with_choice(path, EmbedderChoice::None).unwrap();
    let body = format!("{}{}{}", "A".repeat(65536), "B".repeat(65536), "C".repeat(1200));
    opened.engine.write(&[node("chunked", &body)]).unwrap();
    opened.engine.close().unwrap();
}

#[allow(dead_code)]
pub(crate) fn add_lexical(path: &Path) {
    let opened = Engine::open_with_choice(path, EmbedderChoice::None).unwrap();
    opened
        .engine
        .configure_projections(
            &[projection_spec(
                "biography",
                &[ProjectionRole::Searchable, ProjectionRole::Filterable],
                Some(ProjectionFts { tokenizer: Some("unicode61".into()) }),
                None,
                Some(vec!["profile".into(), "biography".into()]),
            )],
            &[],
        )
        .unwrap();
    for (id, text, biography) in [
        (
            "lexical-a",
            "Café runners <img src=https://evil.invalid/x onerror=alert(1)>",
            "orchid orchid",
        ),
        ("lexical-b", "runner blue", "orchid"),
        ("lexical-twin", "runner blue", "orchid"),
        ("lexical-c", "stone", "stone"),
        ("lexical-d", "pebble", "pebble"),
    ] {
        opened
            .engine
            .write(&[node(
                id,
                &serde_json::json!({"text":text,"profile":{"biography":biography},"status":"open"})
                    .to_string(),
            )])
            .unwrap();
    }
    opened
        .engine
        .write(&[edge(
            "knows",
            "lexical-a",
            "lexical-b",
            "fixture:lexical-edge",
            Some("lexical-edge"),
            Some("café runner edge".into()),
        )])
        .unwrap();
    opened.engine.close().unwrap();
}

#[allow(dead_code)]
pub(crate) fn add_lexical_envelope(path: &Path) -> serde_json::Value {
    let opened = Engine::open_with_choice(path, EmbedderChoice::None).unwrap();
    let names = (0..8).map(|n| format!("{}-{n}", "a".repeat(240))).collect::<Vec<_>>();
    let value = "v".repeat(4096);
    opened
        .engine
        .configure_projections(
            &names
                .iter()
                .map(|name| projection_spec(name, &[ProjectionRole::Filterable], None, None, None))
                .collect::<Vec<_>>(),
            &[],
        )
        .unwrap();
    let prefix = "i".repeat(4080);
    let source_id = "s".repeat(4096);
    let reason = "🦀".repeat(4096);
    let mut writes = vec![];
    for n in 0..100 {
        let mut body = serde_json::Map::new();
        for name in &names {
            body.insert(name.clone(), serde_json::json!(value));
        }
        body.insert("text".into(), serde_json::json!("needle"));
        body.insert("number".into(), serde_json::json!(n));
        let logical_id = format!("{prefix}-{n}");
        writes.push(node_with(
            "document",
            Some(&logical_id),
            &serde_json::Value::Object(body).to_string(),
            &source_id,
            InitialState::Active,
            Some(&reason),
            None,
            None,
        ));
    }
    opened.engine.write(&writes).unwrap();
    opened.engine.close().unwrap();
    serde_json::json!({"op":"lexical","route":"body","query":"needle","filter":{"attributes":names.iter().map(|name|(name.clone(),value.clone())).collect::<Vec<_>>()},"view":{},"limit":100})
}

#[allow(dead_code)]
pub(crate) fn add_lexical_native(path: &Path) {
    let opened = Engine::open_with_choice(path, EmbedderChoice::None).unwrap();
    let text = (0..800).map(|n| format!("q{n}")).collect::<Vec<_>>().join(" ");
    for batch in 0..35 {
        let writes = (batch * 100..(batch + 1) * 100)
            .map(|n| node(&format!("native-lexical-{n}"), &format!("{text} row{n}")))
            .collect::<Vec<_>>();
        opened.engine.write(&writes).unwrap();
    }
    opened.engine.close().unwrap();
}

/// Forensic fixture-only helper: deletes temporary endpoint node rows after
/// strict `Engine::write` + `Engine::close` so Inspector's unresolved-endpoint
/// tests can simulate a pre-0.8.31 / partially damaged store while keeping
/// `Engine::write` strictly validated.
#[allow(dead_code)]
fn remove_forensic_dangling_node_rows(path: &Path, logical_ids: &[&str]) {
    let mut conn = rusqlite::Connection::open(path).expect("open forensic fixture sqlite");
    let tx = conn.transaction().expect("begin forensic cleanup tx");
    let mut cursors: Vec<i64> = Vec::new();
    {
        let mut stmt = tx
            .prepare("SELECT write_cursor FROM canonical_nodes WHERE logical_id = ?1")
            .expect("prepare cursor lookup");
        for logical_id in logical_ids {
            let rows =
                stmt.query_map([*logical_id], |row| row.get::<_, i64>(0)).expect("query cursors");
            for cursor in rows {
                cursors.push(cursor.expect("read cursor"));
            }
        }
    }
    for cursor in cursors {
        tx.execute("DELETE FROM search_index WHERE write_cursor = ?1", [cursor])
            .expect("delete forensic search_index row");
        tx.execute(
            "DELETE FROM _fathomdb_artifact_revisions WHERE artifact_class = 'node' AND write_cursor = ?1",
            [cursor],
        )
        .expect("delete forensic artifact revision row");
        tx.execute("DELETE FROM _fathomdb_projection_terminal WHERE write_cursor = ?1", [cursor])
            .expect("delete forensic projection terminal row");
        tx.execute("DELETE FROM canonical_nodes WHERE write_cursor = ?1", [cursor])
            .expect("delete forensic canonical_nodes row");
    }
    tx.commit().expect("commit forensic cleanup tx");
}

#[allow(dead_code)]
pub(crate) fn add_graph(path: &Path) {
    use fathomdb_engine::{
        ArtifactRevisionId, CanonicalHash, SourceDependencyRegistrationV1, SourceLocator,
        SourceRevisionId, SourceVersionId,
    };
    use sha2::{Digest, Sha256};
    add_many_related(path);
    let opened = Engine::open_with_choice(path, EmbedderChoice::None).unwrap();
    opened
        .engine
        .register_source_dependency(
            SourceDependencyRegistrationV1::new("graph-dependency", "source-r1", "derived-r1")
                .unwrap(),
        )
        .unwrap();
    let source = r#"{"title":"source-title","text":"source body"}"#;
    let digest: String =
        Sha256::digest(source.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    opened
        .engine
        .write(&[provenanced_node(
            Some("alpha"),
            "native graph alpha target",
            "fixture:canonical",
            None,
            WriteProvenanceV1::derived(
                ArtifactRevisionId::new("alpha-r1").unwrap(),
                SourceVersionId::new("source-v1").unwrap(),
                SourceRevisionId::new("source-r1").unwrap(),
                SourceLocator::whole_body(),
                CanonicalHash::sha256(digest.clone()).unwrap(),
            ),
        )])
        .unwrap();
    let mut writes = vec![node("not-retained", "temporary forensic endpoint")];
    for (id, from, to, kind, body) in [
        (
            "parallel-a",
            "derived",
            "alpha",
            "supports",
            Some("full edge é🦀<img src=https://evil.invalid/x>".repeat(5000)),
        ),
        ("parallel-b", "derived", "alpha", "supports", None),
        ("self", "derived", "derived", "reflexive", Some(String::new())),
        ("cycle", "alpha", "derived", "returns", Some("cycle body".into())),
        ("missing", "derived", "not-retained", "supports", Some("missing endpoint body".into())),
    ] {
        writes.push(provenanced_edge(
            kind,
            from,
            to,
            "fixture:canonical",
            Some(id),
            body,
            Some(0.75),
            Some("extractor-v1".into()),
            Some(false),
            WriteProvenanceV1::derived(
                ArtifactRevisionId::new(format!("{id}-r1")).unwrap(),
                SourceVersionId::new("source-v1").unwrap(),
                SourceRevisionId::new("source-r1").unwrap(),
                SourceLocator::whole_body(),
                CanonicalHash::sha256(digest.clone()).unwrap(),
            ),
        ));
    }
    opened.engine.write(&writes).unwrap();
    opened.engine.close().unwrap();
    remove_forensic_dangling_node_rows(path, &["not-retained"]);
}

#[allow(dead_code)]
pub(crate) fn add_graph_visual(path: &Path) {
    add_graph(path);
    let opened = Engine::open_with_choice(path, EmbedderChoice::None).unwrap();
    let writes = (0..10)
        .map(|i| {
            edge(
                "visual",
                "derived",
                if i < 2 { "derived" } else { "alpha" },
                "fixture:visual",
                Some(&format!("visual-{i}")),
                None,
            )
        })
        .collect::<Vec<_>>();
    opened.engine.write(&writes).unwrap();
    opened.engine.close().unwrap();
}

#[allow(dead_code)]
pub(crate) fn add_graph_missing_prefix(path: &Path) {
    let opened = Engine::open_with_choice(path, EmbedderChoice::None).unwrap();
    let from = "p".repeat(5000);
    let to = format!("{}q", "p".repeat(5000));
    opened
        .engine
        .write(&[
            node(&from, "temporary forensic prefix from"),
            node(&to, "temporary forensic prefix to"),
            edge("missing-prefix", &from, &to, "fixture:missing-prefix", Some("prefix-edge"), None),
        ])
        .unwrap();
    opened.engine.close().unwrap();
    remove_forensic_dangling_node_rows(path, &[&from, &to]);
}

#[allow(dead_code)]
pub(crate) fn add_graph_highdegree(path: &Path) {
    let opened = Engine::open_with_choice(path, EmbedderChoice::None).unwrap();
    let missing_ids: Vec<String> = (0..160).map(|i| format!("missing-{i}")).collect();
    let mut writes: Vec<PreparedWrite> =
        missing_ids.iter().map(|id| node(id, "temporary forensic endpoint")).collect();
    writes.extend((0..160).map(|i| {
        edge(
            "bounded-incident",
            "alpha",
            &missing_ids[i],
            "fixture:highdegree",
            Some(&format!("incident-{i}")),
            None,
        )
    }));
    opened.engine.write(&writes).unwrap();
    opened.engine.close().unwrap();
    let missing_refs: Vec<&str> = missing_ids.iter().map(String::as_str).collect();
    remove_forensic_dangling_node_rows(path, &missing_refs);
}

#[allow(dead_code)]
pub(crate) fn comparison_policy(dir: &Path) -> PathBuf {
    use fathomdb_engine::{
        EngineConfig, PhysicalErasurePolicy, PhysicalErasureSelector, QueueResult,
    };
    use std::sync::Arc;
    let path = dir.join("comparison-policy.sqlite");
    let opened = Engine::open_with_choice_and_config(
        &path,
        EmbedderChoice::None,
        EngineConfig {
            physical_erasure_policy: Some(PhysicalErasurePolicy::ExplicitMaintenance),
            ..Default::default()
        },
    )
    .unwrap();
    opened
        .engine
        .write(&[node("alpha", "old comparison needle"), node("beta", "safe unrelated body")])
        .unwrap();
    let mut alpha_props = fathomdb_engine::PropertyMap::new();
    alpha_props.insert(
        "secret_prop".into(),
        fathomdb_engine::PropertyValue::String("ERASED_SECRET_PROP_VALUE".into()),
    );
    alpha_props.insert(
        "title".into(),
        fathomdb_engine::PropertyValue::String("ERASED_SECRET_TITLE".into()),
    );
    opened
        .engine
        .write(&[
            PreparedWrite::Node {
                kind: "document".into(),
                body: "current comparison needle".into(),
                source_id: SourceId::new("fixture:source").unwrap(),
                logical_id: Some("alpha".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(alpha_props),
            },
            node_with(
                "document",
                Some("pending"),
                "pending retained body",
                "fixture:source",
                InitialState::Pending,
                Some("fixture state"),
                None,
                None,
            ),
            PreparedWrite::AdminSchema {
                name: "state".into(),
                kind: "latest_state".into(),
                schema_json: r#"{"type":"object"}"#.into(),
                retention_json: "{}".into(),
            },
        ])
        .unwrap();
    opened
        .engine
        .write(&[PreparedWrite::OpStore {
            collection: "state".into(),
            record_key: "9007199254740993-é🦀".into(),
            schema_id: None,
            body: r#"{"payload":"ordinary exact operational value"}"#.into(),
        }])
        .unwrap();
    opened.engine.drain(25000).unwrap();
    let engine = Arc::new(opened.engine);
    let mut maintenance = engine.begin_erasure_maintenance(1000).unwrap();
    assert!(matches!(
        maintenance
            .queue_physical_erasure(
                PhysicalErasureSelector::SourceAllAtCut { source_id: "fixture:source".into() },
                "60606060606060606060606060606060"
            )
            .unwrap(),
        QueueResult::Accepted { .. }
    ));
    maintenance.close().unwrap();
    drop(maintenance);
    engine.close().unwrap();
    path
}

#[allow(dead_code)]
pub(crate) fn add_comparison_expiry(path: &Path) {
    use fathomdb_engine::{
        ArtifactRevisionId, CanonicalHash, SourceLocator, SourceRevisionId, SourceVersionId,
    };
    use sha2::{Digest, Sha256};
    add_graph(path);
    let source = r#"{"title":"source-title","text":"source body"}"#;
    let digest: String =
        Sha256::digest(source.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let opened = Engine::open_with_choice(path, EmbedderChoice::None).unwrap();
    let end = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
        as i64
        + 8;
    opened
        .engine
        .write(&[provenanced_node(
            Some("alpha"),
            "alpha expires after unpin",
            "fixture:canonical",
            Some(end),
            WriteProvenanceV1::derived(
                ArtifactRevisionId::new("alpha-expiring-r1").unwrap(),
                SourceVersionId::new("source-v1").unwrap(),
                SourceRevisionId::new("source-r1").unwrap(),
                SourceLocator::whole_body(),
                CanonicalHash::sha256(digest).unwrap(),
            ),
        )])
        .unwrap();
    opened.engine.close().unwrap();
}

#[allow(dead_code)]
pub(crate) fn add_ux_hub(path: &Path) {
    let opened = Engine::open_with_choice(path, EmbedderChoice::None).unwrap();
    let mut writes = vec![
        node("ux-seed", r#"{"title":"Seed note","body":"linked project"}"#),
        node("ux-hub", r#"{"title":"Compliance project","body":"many linked notes"}"#),
    ];
    for n in 0..210 {
        writes.push(node(&format!("ux-leaf-{n}"), "ordinary linked note"));
    }
    let ux_edge = |id: String, from: String, to: String| {
        edge(
            "mentions_project",
            &from,
            &to,
            "fixture:ux",
            Some(&id),
            Some("recorded project mention".into()),
        )
    };
    writes.push(ux_edge("ux-first".into(), "ux-seed".into(), "ux-hub".into()));
    for n in 0..210 {
        writes.push(ux_edge(format!("ux-edge-{n}"), "ux-hub".into(), format!("ux-leaf-{n}")));
    }
    opened.engine.write(&writes).unwrap();
    opened.engine.close().unwrap();
}

#[allow(dead_code)]
pub(crate) fn add_properties(path: &Path) {
    use fathomdb_engine::{PropertyMap, PropertyValue};
    let opened = Engine::open_with_choice(path, EmbedderChoice::None).unwrap();
    let mut edge_proj =
        projection_spec("weight_tag", &[ProjectionRole::Filterable], None, None, None);
    edge_proj.entity_class = PropertyEntityClass::Edge;
    opened
        .engine
        .configure_projections(
            &[
                projection_spec(
                    "topic",
                    &[ProjectionRole::Filterable, ProjectionRole::Searchable],
                    Some(ProjectionFts { tokenizer: Some("unicode61".into()) }),
                    None,
                    None,
                ),
                edge_proj,
            ],
            &[],
        )
        .unwrap();

    let mut node_props = PropertyMap::new();
    node_props.insert("topic".into(), PropertyValue::String("botany".into()));
    node_props.insert("big_i64".into(), PropertyValue::Int(9007199254740993));
    node_props.insert("empty_str".into(), PropertyValue::String(String::new()));
    node_props.insert("verified".into(), PropertyValue::Bool(true));
    node_props
        .insert("xss_img".into(), PropertyValue::String("<img src=x onerror=alert(1)>".into()));
    node_props
        .insert("script".into(), PropertyValue::String("<script>window.__xss=1</script>".into()));
    node_props
        .insert("\"><svg onload=alert(1)>".into(), PropertyValue::String("hostile-key-val".into()));

    let mut edge_props = PropertyMap::new();
    edge_props.insert("weight_tag".into(), PropertyValue::String("heavy".into()));
    edge_props.insert("edge_big".into(), PropertyValue::Int(9007199254740993));
    edge_props.insert("xss_svg".into(), PropertyValue::String("\"><svg onload=alert(1)>".into()));

    opened
        .engine
        .write(&[
            PreparedWrite::Node {
                kind: "document".into(),
                body: "plain text body without json".into(),
                source_id: SourceId::new("fixture:props").unwrap(),
                logical_id: Some("prop-node".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(node_props),
            },
            PreparedWrite::Node {
                kind: "document".into(),
                body: "plain text body with null properties".into(),
                source_id: SourceId::new("fixture:props").unwrap(),
                logical_id: Some("null-props".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
            },
            PreparedWrite::Edge {
                kind: "relates".into(),
                from: "prop-node".into(),
                to: "alpha".into(),
                source_id: SourceId::new("fixture:props").unwrap(),
                logical_id: Some("prop-edge".into()),
                body: Some("plain edge text body".into()),
                t_valid: None,
                t_invalid: None,
                confidence: Some(0.95),
                extractor_model_id: None,
                temporal_fallback: None,
                properties: Some(edge_props),
            },
        ])
        .unwrap();
    opened.engine.close().unwrap();
}

#[allow(dead_code)]
pub(crate) fn add_properties_raw(path: &Path) {
    let opened = Engine::open_with_choice(path, EmbedderChoice::None).unwrap();
    opened
        .engine
        .write(&[
            node("prop-raw-node", "plain text body without json"),
            edge(
                "relates",
                "prop-raw-node",
                "alpha",
                "fixture:props-raw",
                Some("prop-raw-edge"),
                Some("plain edge text body".into()),
            ),
        ])
        .unwrap();
    opened.engine.close().unwrap();
    drop(opened);

    let node_raw = r#"{"huge":9007199254740993123456789,"nested":{"nil":null,"empty":"","img":"<img src=x onerror=alert(1)>"},"script":"<script>window.__xss=1</script>","\"><svg onload=alert(1)>":"hostile-key-val"}"#;
    let edge_raw = r#"{"edge_huge":9007199254740993123456789,"xss":"\"><svg onload=alert(1)>"}"#;
    let c = rusqlite::Connection::open(path).unwrap();
    c.execute(
        "UPDATE canonical_nodes SET properties=?1 WHERE logical_id='prop-raw-node'",
        [node_raw],
    )
    .unwrap();
    c.execute(
        "UPDATE canonical_edges SET properties=?1 WHERE logical_id='prop-raw-edge'",
        [edge_raw],
    )
    .unwrap();
}

#[allow(dead_code)]
pub(crate) fn add_graph_history(path: &Path) {
    use fathomdb_engine::{
        ArtifactRevisionId, CanonicalHash, PropertyMap, PropertyValue, SourceLocator,
        SourceRevisionId, SourceVersionId,
    };
    use sha2::{Digest, Sha256};

    let src_body = "historical graph source body";
    let digest: String =
        Sha256::digest(src_body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let derived = |rev: &str| {
        WriteProvenanceV1::derived(
            ArtifactRevisionId::new(rev).unwrap(),
            SourceVersionId::new("hist-v1").unwrap(),
            SourceRevisionId::new("hist-src-r1").unwrap(),
            SourceLocator::whole_body(),
            CanonicalHash::sha256(digest.clone()).unwrap(),
        )
    };
    let mk_node = |id: &str, rev: &str, body: &str, stage: &str, xss: Option<&str>| {
        let mut props = PropertyMap::new();
        props.insert("stage".into(), PropertyValue::String(stage.into()));
        props.insert("big_i64".into(), PropertyValue::Int(9_007_199_254_740_993));
        if let Some(payload) = xss {
            props.insert("xss".into(), PropertyValue::String(payload.into()));
        }
        PreparedWrite::ProvenancedNode(fathomdb_engine::ProvenancedNodeV1 {
            kind: "document".into(),
            body: body.into(),
            source_id: SourceId::new("fixture:hist").unwrap(),
            logical_id: Some(id.into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(props),
            provenance: derived(rev),
        })
    };
    let mk_edge = |id: &str, rev: &str, from: &str, to: &str, ver: &str| {
        let mut props = PropertyMap::new();
        props.insert("ver".into(), PropertyValue::String(ver.into()));
        props.insert("edge_big_i64".into(), PropertyValue::Int(9_007_199_254_740_993));
        props.insert("edge_xss".into(), PropertyValue::String("\"><svg onload=alert(1)>".into()));
        PreparedWrite::ProvenancedEdge(fathomdb_engine::ProvenancedEdgeV1 {
            kind: "links".into(),
            from: from.into(),
            to: to.into(),
            source_id: SourceId::new("fixture:hist").unwrap(),
            logical_id: Some(id.into()),
            body: Some(format!("edge {ver}")),
            t_valid: None,
            t_invalid: None,
            confidence: Some(0.9),
            extractor_model_id: Some("extractor-v1".into()),
            temporal_fallback: Some(false),
            properties: Some(props),
            provenance: derived(rev),
        })
    };

    let opened = Engine::open_with_choice(path, EmbedderChoice::None).unwrap();
    opened
        .engine
        .write(&[
            provenanced_node(
                Some("hist-src"),
                src_body,
                "fixture:hist",
                None,
                WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("hist-src-r1").unwrap(),
                    SourceVersionId::new("hist-v1").unwrap(),
                ),
            ),
            mk_node("hist-root", "hist-root-r1", "root v1", "v1", None),
            mk_node(
                "hist-early",
                "hist-early-r1",
                "early v1",
                "early",
                Some("<img src=x onerror=alert(1)>"),
            ),
            mk_edge("e-early", "e-early-r1", "hist-root", "hist-early", "e1"),
        ])
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(15));
    opened
        .engine
        .write(&[
            mk_node("hist-root", "hist-root-r2", "root v2", "v2", None),
            mk_node("hist-late", "hist-late-r2", "late v2", "late", None),
            mk_edge("e-late", "e-late-r2", "hist-root", "hist-late", "e2"),
        ])
        .unwrap();
    opened.engine.close().unwrap();
}

#[allow(dead_code)]
pub(crate) fn add_scoped(path: &Path) {
    use fathomdb_engine::{
        ArtifactRevisionId, CanonicalHash, LifecycleState, ScopePolicy,
        SourceDependencyRegistrationV1, SourceLocator, SourceRevisionId, SourceVersionId,
    };
    use sha2::{Digest, Sha256};

    let open_scoped = |policy: ScopePolicy| {
        Engine::open_with_choice_and_config(
            path,
            EmbedderChoice::None,
            EngineConfig { scope_policy: policy, ..EngineConfig::default() },
        )
        .unwrap()
    };

    // 1. Default ("") scope: declarations, shared-key op-store rows, and default shared-node.
    {
        let opened = open_scoped(ScopePolicy::Unscoped);
        opened
            .engine
            .configure_projections(
                &[projection_spec(
                    "summary",
                    &[ProjectionRole::Filterable, ProjectionRole::Searchable],
                    Some(ProjectionFts::default()),
                    None,
                    None,
                )],
                &[],
            )
            .unwrap();
        opened
            .engine
            .write(&[
                PreparedWrite::AdminSchema {
                    name: "scoped-state".into(),
                    kind: "latest_state".into(),
                    schema_json: r#"{"type":"object"}"#.into(),
                    retention_json: "{}".into(),
                },
                PreparedWrite::AdminSchema {
                    name: "scoped-log".into(),
                    kind: "append_only_log".into(),
                    schema_json: r#"{"type":"object"}"#.into(),
                    retention_json: "{}".into(),
                },
                node(
                    "shared-node",
                    r#"{"title":"Default Shared Title","summary":"shared orchid default-only-token"}"#,
                ),
            ])
            .unwrap();
        opened
            .engine
            .write(&[
                PreparedWrite::OpStore {
                    collection: "scoped-state".into(),
                    record_key: "shared-key".into(),
                    schema_id: None,
                    body: r#"{"owner":"default"}"#.into(),
                },
                PreparedWrite::OpStore {
                    collection: "scoped-log".into(),
                    record_key: "shared-key".into(),
                    schema_id: None,
                    body: r#"{"owner":"default"}"#.into(),
                },
            ])
            .unwrap();
        opened.engine.drain(15_000).unwrap();
        opened.engine.close().unwrap();
    }

    // 2. Scopes "alpha" and "beta" with colliding logical_id, revision_id, and record_key.
    for (scope_name, title_prefix, unique_token) in
        [("alpha", "Alpha", "alpha-only-token"), ("beta", "Beta", "beta-only-token")]
    {
        let src_body = format!(
            r#"{{"title":"{title_prefix} Source","summary":"{scope_name} source orchid {unique_token}"}}"#
        );
        let digest: String =
            Sha256::digest(src_body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        let derived_prov = |rev: &str| {
            WriteProvenanceV1::derived(
                ArtifactRevisionId::new(rev).unwrap(),
                SourceVersionId::new("shared-v1").unwrap(),
                SourceRevisionId::new("shared-src-r1").unwrap(),
                SourceLocator::whole_body(),
                CanonicalHash::sha256(digest.clone()).unwrap(),
            )
        };
        let opened = open_scoped(ScopePolicy::single(scope_name));
        opened
            .engine
            .write(&[
                provenanced_node(
                    Some("shared-source"),
                    &src_body,
                    "fixture:scoped",
                    None,
                    WriteProvenanceV1::canonical(
                        ArtifactRevisionId::new("shared-src-r1").unwrap(),
                        SourceVersionId::new("shared-v1").unwrap(),
                    ),
                ),
                provenanced_node(
                    Some("shared-derived"),
                    &format!(
                        r#"{{"title":"{title_prefix} Derived","summary":"{scope_name} derived orchid {unique_token}"}}"#
                    ),
                    "fixture:scoped",
                    None,
                    derived_prov("shared-der-r1"),
                ),
                provenanced_node(
                    Some("shared-node"),
                    &format!(
                        r#"{{"title":"{title_prefix} Shared Title","summary":"shared orchid {unique_token}"}}"#
                    ),
                    "fixture:scoped",
                    None,
                    derived_prov("shared-node-r1"),
                ),
                provenanced_node(
                    Some("shared-peer"),
                    &format!(
                        r#"{{"title":"{title_prefix} Peer","summary":"{scope_name} peer orchid {unique_token}"}}"#
                    ),
                    "fixture:scoped",
                    None,
                    derived_prov("shared-peer-r1"),
                ),
                provenanced_edge(
                    "relates",
                    "shared-node",
                    "shared-peer",
                    "fixture:scoped",
                    Some("shared-edge"),
                    None,
                    Some(0.95),
                    None,
                    None,
                    derived_prov("shared-edge-r1"),
                ),
                PreparedWrite::OpStore {
                    collection: "scoped-state".into(),
                    record_key: "shared-key".into(),
                    schema_id: None,
                    body: format!(r#"{{"owner":"{scope_name}"}}"#),
                },
                PreparedWrite::OpStore {
                    collection: "scoped-log".into(),
                    record_key: "shared-key".into(),
                    schema_id: None,
                    body: format!(r#"{{"owner":"{scope_name}"}}"#),
                },
            ])
            .unwrap();
        opened
            .engine
            .register_source_dependency(
                SourceDependencyRegistrationV1::new("shared-dep", "shared-src-r1", "shared-der-r1")
                    .unwrap(),
            )
            .unwrap();
        opened.engine.drain(15_000).unwrap();
        opened.engine.close().unwrap();
    }

    // 3. Scope "hidden-inactive": ONLY inactive (pending + soft-deleted) rows for D-01 proof.
    {
        let opened = open_scoped(ScopePolicy::single("hidden-inactive"));
        opened
            .engine
            .write(&[
                node_with(
                    "document",
                    Some("secret-pending"),
                    r#"{"title":"Hidden Pending","summary":"hidden-inactive-token"}"#,
                    "fixture:hidden",
                    InitialState::Pending,
                    Some("pending-only"),
                    None,
                    None,
                ),
                node_with(
                    "document",
                    Some("secret-deleted"),
                    r#"{"title":"Hidden Deleted","summary":"hidden-inactive-token"}"#,
                    "fixture:hidden",
                    InitialState::Active,
                    None,
                    None,
                    None,
                ),
            ])
            .unwrap();
        opened.engine.transition("secret-deleted", LifecycleState::Deleted, None).unwrap();
        opened.engine.drain(15_000).unwrap();
        opened.engine.close().unwrap();
    }
}

#[allow(dead_code)]
pub(crate) fn add_parity_0839(path: &Path) {
    use fathomdb_engine::{
        ArtifactRevisionId, CanonicalHash, PropertyMap, PropertyValue, ScopePolicy, SourceLocator,
        SourceRevisionId, SourceVersionId,
    };
    use sha2::{Digest, Sha256};

    let open_scoped = |policy: ScopePolicy| {
        Engine::open_with_choice_and_config(
            path,
            EmbedderChoice::None,
            EngineConfig { scope_policy: policy, ..EngineConfig::default() },
        )
        .unwrap()
    };

    let seed_scope = |policy: ScopePolicy,
                      prefix: &str,
                      specs: &[(&str, &str, f64, i64, i64, &str, bool)]| {
        let opened = open_scoped(policy);
        if prefix == "default" {
            opened
                .engine
                .configure_projections(
                    &[
                        projection_spec("tier", &[ProjectionRole::Filterable], None, None, None),
                        projection_spec("score", &[ProjectionRole::Filterable], None, None, None),
                        projection_spec("rank", &[ProjectionRole::Filterable], None, None, None),
                        projection_spec(
                            "summary",
                            &[ProjectionRole::Filterable, ProjectionRole::Searchable],
                            Some(ProjectionFts::default()),
                            None,
                            None,
                        ),
                    ],
                    &[],
                )
                .unwrap();
        }
        let src_body = format!("parity 0839 canonical source for {prefix}");
        let digest: String =
            Sha256::digest(src_body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        let src_rev = format!("{prefix}-p0839-src-r1");
        let src_ver = format!("{prefix}-p0839-v1");
        let derived = |rev: &str| {
            WriteProvenanceV1::derived(
                ArtifactRevisionId::new(rev).unwrap(),
                SourceVersionId::new(&src_ver).unwrap(),
                SourceRevisionId::new(&src_rev).unwrap(),
                SourceLocator::whole_body(),
                CanonicalHash::sha256(digest.clone()).unwrap(),
            )
        };

        let mut root_props = PropertyMap::new();
        root_props.insert("tier".into(), PropertyValue::String("root".into()));
        root_props.insert("score".into(), PropertyValue::Float(1.0));
        root_props.insert("rank".into(), PropertyValue::Int(0));

        let mut writes = vec![
            provenanced_node(
                Some(&format!("{prefix}-p0839-src")),
                &src_body,
                "fixture:parity0839",
                None,
                WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new(&src_rev).unwrap(),
                    SourceVersionId::new(&src_ver).unwrap(),
                ),
            ),
            PreparedWrite::ProvenancedNode(fathomdb_engine::ProvenancedNodeV1 {
                kind: "document".into(),
                body: format!(
                    r#"{{"title":"Parity Root {prefix}","summary":"parity root beacon {prefix}"}}"#
                ),
                source_id: SourceId::new("fixture:parity0839").unwrap(),
                logical_id: Some("parity-root".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(root_props),
                provenance: derived(&format!("{prefix}-p0839-root-r1")),
            }),
        ];

        for &(id, tier, score, rank, priority, tag, active) in specs {
            let mut nprops = PropertyMap::new();
            nprops.insert("tier".into(), PropertyValue::String(tier.into()));
            nprops.insert("score".into(), PropertyValue::Float(score));
            nprops.insert("rank".into(), PropertyValue::Int(rank));
            writes.push(PreparedWrite::ProvenancedNode(fathomdb_engine::ProvenancedNodeV1 {
                kind: "document".into(),
                body: format!(
                    r#"{{"title":"{id}","summary":"parity orchid {prefix} {tier} {tag} item {rank}"}}"#
                ),
                source_id: SourceId::new("fixture:parity0839").unwrap(),
                logical_id: Some(id.into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(nprops),
                provenance: derived(&format!("{prefix}-{id}-r1")),
            }));

            let mut eprops = PropertyMap::new();
            eprops.insert("priority".into(), PropertyValue::Int(priority));
            eprops.insert("tag".into(), PropertyValue::String(tag.into()));
            eprops.insert("active".into(), PropertyValue::Bool(active));
            writes.push(PreparedWrite::ProvenancedEdge(fathomdb_engine::ProvenancedEdgeV1 {
                kind: "links".into(),
                from: "parity-root".into(),
                to: id.into(),
                source_id: SourceId::new("fixture:parity0839").unwrap(),
                logical_id: Some(format!("edge-{id}")),
                body: None,
                t_valid: None,
                t_invalid: None,
                confidence: Some(0.95),
                extractor_model_id: None,
                temporal_fallback: None,
                properties: Some(eprops),
                provenance: derived(&format!("{prefix}-edge-{id}-r1")),
            }));
        }

        opened.engine.write(&writes).unwrap();
        opened.engine.drain(15_000).unwrap();
        opened.engine.close().unwrap();
    };

    seed_scope(
        ScopePolicy::Unscoped,
        "default",
        &[
            ("parity-target-1", "gold", 0.95, 1, 10, "alpha", true),
            ("parity-target-2", "gold", 0.85, 2, 8, "beta", true),
            ("parity-target-3", "silver", 0.70, 3, 6, "alpha", false),
            ("parity-target-4", "silver", 0.55, 4, 4, "gamma", true),
            ("parity-target-5", "bronze", 0.35, 5, 2, "beta", false),
            ("parity-target-6", "bronze", 0.15, 6, 1, "delta", true),
        ],
    );
    seed_scope(
        ScopePolicy::single("alpha"),
        "alpha",
        &[
            ("parity-target-1", "gold", 0.90, 1, 10, "alpha", true),
            ("parity-target-2", "gold", 0.75, 2, 6, "beta", true),
            ("parity-target-3", "silver", 0.40, 3, 2, "alpha", false),
        ],
    );
    seed_scope(
        ScopePolicy::single("beta"),
        "beta",
        &[
            ("parity-target-1", "beta_only", 0.80, 11, 9, "beta", true),
            ("parity-target-2", "beta_only", 0.50, 12, 3, "delta", false),
        ],
    );
}

#[cfg(feature = "cached-cpu")]
#[allow(dead_code)]
pub(crate) fn parity_0839_vector(dir: &Path) -> PathBuf {
    use fathomdb_engine::{PropertyMap, PropertyValue};

    configure_runtime(RuntimeSqliteMode::Diagnostics).unwrap();
    let path = dir.join("parity-0839-vector.sqlite");
    let opened = Engine::open_with_choice_and_config(
        &path,
        EmbedderChoice::Default,
        EngineConfig {
            scheduler_runtime_threads: Some(1),
            embedder_pool_size: Some(1),
            embedder_call_timeout_ms: Some(25_000),
            ..EngineConfig::default()
        },
    )
    .unwrap();
    opened
        .engine
        .configure_projections(
            &[
                projection_spec("tier", &[ProjectionRole::Filterable], None, None, None),
                projection_spec("rank", &[ProjectionRole::Filterable], None, None, None),
                projection_spec(
                    "summary",
                    &[ProjectionRole::Searchable],
                    None,
                    Some(projection_vector(None)),
                    None,
                ),
            ],
            &[],
        )
        .unwrap();

    let mk_node = |id: &str, body: &str, tier: &str, rank: i64| {
        let mut props = PropertyMap::new();
        props.insert("tier".into(), PropertyValue::String(tier.into()));
        props.insert("rank".into(), PropertyValue::Int(rank));
        PreparedWrite::Node {
            kind: "doc".into(),
            body: body.into(),
            source_id: SourceId::new("fixture:parity0839-vec").unwrap(),
            logical_id: Some(id.into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(props),
        }
    };
    opened
        .engine
        .write(&[
            mk_node(
                "vec-anchor-gold",
                r#"{"summary":"orbital telemetry calibration beacon primary gold station"}"#,
                "gold",
                1,
            ),
            mk_node(
                "vec-peer-silver",
                r#"{"summary":"orbital telemetry calibration beacon secondary silver station"}"#,
                "silver",
                2,
            ),
            mk_node(
                "vec-neighbor-gold",
                r#"{"summary":"lunar relay dish gold maintenance checklist"}"#,
                "gold",
                3,
            ),
            mk_node(
                "vec-neighbor-silver",
                r#"{"summary":"deep space antenna silver schedule"}"#,
                "silver",
                4,
            ),
            edge(
                "links",
                "vec-anchor-gold",
                "vec-neighbor-gold",
                "fixture:parity0839-vec",
                Some("vec-edge-1"),
                Some("links gold anchor to lunar relay".into()),
            ),
            edge(
                "links",
                "vec-anchor-gold",
                "vec-neighbor-silver",
                "fixture:parity0839-vec",
                Some("vec-edge-2"),
                Some("links gold anchor to antenna".into()),
            ),
        ])
        .unwrap();
    opened.engine.drain(60_000).unwrap();
    opened.engine.close().unwrap();

    // Establish Engine-owned 45-probe baseline for read-only cached-cpu attachment.
    let baseline = Engine::open_with_choice_and_config(
        &path,
        EmbedderChoice::Default,
        EngineConfig {
            scheduler_runtime_threads: Some(1),
            embedder_pool_size: Some(1),
            embedder_call_timeout_ms: Some(25_000),
            ..EngineConfig::default()
        },
    )
    .unwrap();
    baseline.engine.close().unwrap();
    path
}

#[allow(dead_code)]
pub(crate) fn parity_0840(dir: &Path) -> PathBuf {
    use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
    use fathomdb_engine::{
        ActivateStagedSourceV1, ActuationBatchV1, ActuationOperationV1, ActuationOutcomeV1,
        ArtifactRevisionId, CanonicalHash, PropertyMap, PropertyValue, ProvenancedNodeV1,
        ScopePolicy, SourceDependencyRegistrationV1, SourceLocator, SourceRevisionId,
        SourceVersionId, TestEmbedderChoice, VectorRetentionMode,
    };
    use sha2::{Digest, Sha256};
    use std::sync::Arc;

    #[derive(Clone, Debug)]
    struct Parity0840Embedder {
        dim: u32,
    }

    impl Embedder for Parity0840Embedder {
        fn identity(&self) -> EmbedderIdentity {
            EmbedderIdentity::new(
                env!("INSPECTOR_DEFAULT_NAME"),
                env!("INSPECTOR_DEFAULT_REVISION"),
                self.dim,
            )
        }

        fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
            let mut out = vec![0.0_f32; self.dim as usize];
            let mut h: u64 = 0xcbf29ce484222325;
            for b in text.as_bytes() {
                h ^= u64::from(*b);
                h = h.wrapping_mul(0x100000001b3);
            }
            for (i, slot) in out.iter_mut().enumerate() {
                h ^= (i as u64).wrapping_add(0x9e3779b97f4a7c15);
                h = h.wrapping_mul(0x100000001b3);
                let unit = ((h >> 40) as f32) / ((1u32 << 24) as f32);
                *slot = (unit * 2.0) - 1.0;
            }
            let norm = out.iter().map(|v| v * v).sum::<f32>().sqrt();
            if norm > 0.0 {
                for v in &mut out {
                    *v /= norm;
                }
            }
            Ok(out)
        }
    }

    configure_runtime(RuntimeSqliteMode::Diagnostics).unwrap();
    let path = dir.join("parity-0840.sqlite");
    let default_dim: u32 = env!("INSPECTOR_DEFAULT_DIMENSION").parse().unwrap();
    let emb: Arc<dyn Embedder> = Arc::new(Parity0840Embedder { dim: default_dim });
    let open_active_only = |scope_policy: ScopePolicy| {
        let mut cfg =
            EngineConfig::default().with_vector_retention(VectorRetentionMode::ActiveOnly);
        cfg.scope_policy = scope_policy;
        Engine::open_with_test_choice_and_config_for_test(
            &path,
            TestEmbedderChoice::Caller(Arc::clone(&emb)),
            cfg,
        )
        .unwrap()
    };

    // 1. Initialize ActiveOnly Schema 42 DB and register vector kinds.
    {
        let opened = open_active_only(ScopePolicy::Unscoped);
        opened.engine.configure_vector_kind_for_test("note").unwrap();
        opened.engine.configure_vector_kind_for_test("chunk").unwrap();
        opened.engine.close().unwrap();
    }
    // Use chunk_rows = 4 so small fixture batches create multiple chunks and real compaction.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute(
            "UPDATE _fathomdb_embedder_profiles SET chunk_rows = 4 WHERE profile = 'default'",
            [],
        )
        .unwrap();
    }

    // 2. Default scope (""): ActiveOnly churn + compact + observable dead slots & non-active live
    //    staged vector + post-ActivateStagedSource parent/chunks with inline properties +
    //    high-fanout hub (105 active edges).
    {
        let opened = open_active_only(ScopePolicy::Unscoped);
        let batch_v1: Vec<PreparedWrite> = (0..8_usize)
            .map(|i| {
                node_with(
                    "note",
                    Some(&format!("churn-{i}")),
                    &format!("churn v1 body {i}"),
                    "fixture:p0840-churn",
                    InitialState::Active,
                    None,
                    None,
                    None,
                )
            })
            .collect();
        opened.engine.write(&batch_v1).unwrap();
        opened.engine.drain(30_000).unwrap();

        // Supersede slots 1..4 of both 4-slot chunks (75% dead) -> compact() repacks them.
        let batch_v2: Vec<PreparedWrite> = [1_usize, 2, 3, 5, 6, 7]
            .into_iter()
            .map(|i| {
                node_with(
                    "note",
                    Some(&format!("churn-{i}")),
                    &format!("churn v2 body {i}"),
                    "fixture:p0840-churn",
                    InitialState::Active,
                    None,
                    None,
                    None,
                )
            })
            .collect();
        opened.engine.write(&batch_v2).unwrap();
        opened.engine.drain(30_000).unwrap();

        let compact_report = opened.engine.compact(64).unwrap();
        assert!(
            compact_report.vector_chunks_compacted > 0,
            "parity-0840 fixture must exercise real vector chunk compaction"
        );

        // Supersede 1 note (`churn-0`) after compact() so that 2-slot chunk stays alive with
        // an observable dead slot in default scope (alongside retired `chunk:v1-1`), and stage
        // 1 Pending note so non_active_live_vectors > 0 is observable in UI/API.
        opened
            .engine
            .write(&[
                node_with(
                    "note",
                    Some("churn-0"),
                    "churn v3 body 0 after compact",
                    "fixture:p0840-churn",
                    InitialState::Active,
                    None,
                    None,
                    None,
                ),
                node_with(
                    "note",
                    Some("staged-pending-note"),
                    "pending staged note with live non-active vector",
                    "fixture:p0840-pending",
                    InitialState::Pending,
                    None,
                    None,
                    None,
                ),
            ])
            .unwrap();
        opened.engine.drain(30_000).unwrap();

        // Post-ActivateStagedSource: v1 Active parent + derived chunk, then v2 Pending parent +
        // 2 derived Pending chunks with inline properties, activated atomically with supersede.
        let v1_body = "staged parent v1 canonical body";
        let v1_digest: String =
            Sha256::digest(v1_body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        let mut v1_props = PropertyMap::new();
        v1_props.insert("edition".into(), PropertyValue::String("v1".into()));
        v1_props.insert("status".into(), PropertyValue::String("retired_after_cutover".into()));

        let v2_body = "staged parent v2 canonical body after atomic cutover";
        let v2_digest: String =
            Sha256::digest(v2_body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        let mut v2_props = PropertyMap::new();
        v2_props.insert("edition".into(), PropertyValue::String("v2".into()));
        v2_props.insert("stage_source".into(), PropertyValue::String("cutover_ok".into()));
        v2_props.insert("rank".into(), PropertyValue::Int(42));

        let mut c1_props = PropertyMap::new();
        c1_props.insert("chunk_index".into(), PropertyValue::Int(0));
        c1_props.insert("topic".into(), PropertyValue::String("staged-cutover".into()));

        let mut c2_props = PropertyMap::new();
        c2_props.insert("chunk_index".into(), PropertyValue::Int(1));
        c2_props.insert("topic".into(), PropertyValue::String("staged-cutover".into()));

        opened
            .engine
            .write(&[
                PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                    kind: "document".into(),
                    body: v1_body.into(),
                    source_id: SourceId::new("fixture:p0840-staged-v1").unwrap(),
                    logical_id: Some("doc:staged-parent".into()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: Some(v1_props),
                    provenance: WriteProvenanceV1::canonical(
                        ArtifactRevisionId::new("rev:doc-v1").unwrap(),
                        SourceVersionId::new("ver:doc-v1").unwrap(),
                    ),
                }),
                PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                    kind: "chunk".into(),
                    body: "v1 chunk one body".into(),
                    source_id: SourceId::new("fixture:p0840-staged-v1").unwrap(),
                    logical_id: Some("chunk:v1-1".into()),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                    provenance: WriteProvenanceV1::derived(
                        ArtifactRevisionId::new("rev:chunk-v1-1").unwrap(),
                        SourceVersionId::new("ver:doc-v1").unwrap(),
                        SourceRevisionId::new("rev:doc-v1").unwrap(),
                        SourceLocator::whole_body(),
                        CanonicalHash::sha256(v1_digest).unwrap(),
                    ),
                }),
                PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                    kind: "document".into(),
                    body: v2_body.into(),
                    source_id: SourceId::new("fixture:p0840-staged-v2").unwrap(),
                    logical_id: Some("doc:staged-parent-v2".into()),
                    state: InitialState::Pending,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: Some(v2_props),
                    provenance: WriteProvenanceV1::canonical(
                        ArtifactRevisionId::new("rev:doc-v2").unwrap(),
                        SourceVersionId::new("ver:doc-v2").unwrap(),
                    ),
                }),
                PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                    kind: "chunk".into(),
                    body: "v2 derived chunk one staged vector body".into(),
                    source_id: SourceId::new("fixture:p0840-staged-v2").unwrap(),
                    logical_id: Some("chunk:v2-1".into()),
                    state: InitialState::Pending,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: Some(c1_props),
                    provenance: WriteProvenanceV1::derived(
                        ArtifactRevisionId::new("rev:chunk-v2-1").unwrap(),
                        SourceVersionId::new("ver:doc-v2").unwrap(),
                        SourceRevisionId::new("rev:doc-v2").unwrap(),
                        SourceLocator::whole_body(),
                        CanonicalHash::sha256(v2_digest.clone()).unwrap(),
                    ),
                }),
                PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                    kind: "chunk".into(),
                    body: "v2 derived chunk two staged vector body".into(),
                    source_id: SourceId::new("fixture:p0840-staged-v2").unwrap(),
                    logical_id: Some("chunk:v2-2".into()),
                    state: InitialState::Pending,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: Some(c2_props),
                    provenance: WriteProvenanceV1::derived(
                        ArtifactRevisionId::new("rev:chunk-v2-2").unwrap(),
                        SourceVersionId::new("ver:doc-v2").unwrap(),
                        SourceRevisionId::new("rev:doc-v2").unwrap(),
                        SourceLocator::whole_body(),
                        CanonicalHash::sha256(v2_digest).unwrap(),
                    ),
                }),
            ])
            .unwrap();
        for dep in [
            SourceDependencyRegistrationV1::new("dep:p0840:v1:1", "rev:doc-v1", "rev:chunk-v1-1")
                .unwrap(),
            SourceDependencyRegistrationV1::new("dep:p0840:v2:1", "rev:doc-v2", "rev:chunk-v2-1")
                .unwrap(),
            SourceDependencyRegistrationV1::new("dep:p0840:v2:2", "rev:doc-v2", "rev:chunk-v2-2")
                .unwrap(),
        ] {
            opened.engine.register_source_dependency(dep).unwrap();
        }
        opened.engine.drain(30_000).unwrap();

        let batch = ActuationBatchV1::new(
            "act:p0840-cutover-v2",
            vec![ActuationOperationV1::ActivateStagedSource(
                ActivateStagedSourceV1::new("doc:staged-parent-v2", "rev:doc-v2")
                    .unwrap()
                    .with_supersede("doc:staged-parent", "rev:doc-v1")
                    .unwrap()
                    .with_reason("0.8.40 inspector fixture cutover")
                    .with_require_embedded(true),
            )],
        )
        .unwrap();
        let receipt = opened.engine.actuate(batch).unwrap();
        assert!(
            matches!(
                receipt.outcome,
                ActuationOutcomeV1::Committed | ActuationOutcomeV1::CommittedClosurePending
            ),
            "expected ActivateStagedSource commit, got {:?}",
            receipt.outcome
        );
        opened.engine.drain(30_000).unwrap();

        // High-fanout hub (> 100 active provenanced edges: 105 leaves) for multi-page graph_serving.
        let hub_src_body = "high fanout hub 0840 canonical provenance source";
        let hub_src_digest: String =
            Sha256::digest(hub_src_body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        let hub_derived = |rev: &str| {
            WriteProvenanceV1::derived(
                ArtifactRevisionId::new(rev).unwrap(),
                SourceVersionId::new("ver:hub-0840").unwrap(),
                SourceRevisionId::new("rev:hub-0840-src").unwrap(),
                SourceLocator::whole_body(),
                CanonicalHash::sha256(hub_src_digest.clone()).unwrap(),
            )
        };
        let mut hub_writes = Vec::with_capacity(212);
        hub_writes.push(provenanced_node(
            Some("hub-0840-src"),
            hub_src_body,
            "fixture:p0840-hub",
            None,
            WriteProvenanceV1::canonical(
                ArtifactRevisionId::new("rev:hub-0840-src").unwrap(),
                SourceVersionId::new("ver:hub-0840").unwrap(),
            ),
        ));
        hub_writes.push(PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
            kind: "document".into(),
            body: "high fanout hub 0840 root".into(),
            source_id: SourceId::new("fixture:p0840-hub").unwrap(),
            logical_id: Some("hub-0840".into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
            provenance: hub_derived("rev:hub-0840-root"),
        }));
        for i in 0..105_usize {
            let leaf_id = format!("hub-leaf-{i:03}");
            hub_writes.push(PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "document".into(),
                body: format!("hub leaf {i:03} body"),
                source_id: SourceId::new("fixture:p0840-hub").unwrap(),
                logical_id: Some(leaf_id.clone()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: hub_derived(&format!("rev:hub-leaf-{i:03}")),
            }));
            hub_writes.push(PreparedWrite::ProvenancedEdge(fathomdb_engine::ProvenancedEdgeV1 {
                kind: "links".into(),
                from: "hub-0840".into(),
                to: leaf_id,
                source_id: SourceId::new("fixture:p0840-hub").unwrap(),
                logical_id: Some(format!("hub-edge-{i:03}")),
                body: None,
                t_valid: None,
                t_invalid: None,
                confidence: Some(0.9),
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
                provenance: hub_derived(&format!("rev:hub-edge-{i:03}")),
            }));
        }
        opened.engine.write(&hub_writes).unwrap();
        opened.engine.drain(30_000).unwrap();
        opened.engine.close().unwrap();
    }

    // 3. Second scope ("tenant-b") with distinct vector chunks to verify strict scope isolation.
    {
        let opened = open_active_only(ScopePolicy::single("tenant-b"));
        opened
            .engine
            .write(&[
                node_with(
                    "note",
                    Some("tb-note-0"),
                    "tenant-b vector note zero",
                    "fixture:p0840-tb",
                    InitialState::Active,
                    None,
                    None,
                    None,
                ),
                node_with(
                    "note",
                    Some("tb-note-1"),
                    "tenant-b vector note one v1",
                    "fixture:p0840-tb",
                    InitialState::Active,
                    None,
                    None,
                    None,
                ),
                node_with(
                    "note",
                    Some("tb-note-2"),
                    "tenant-b vector note two",
                    "fixture:p0840-tb",
                    InitialState::Active,
                    None,
                    None,
                    None,
                ),
            ])
            .unwrap();
        opened.engine.drain(30_000).unwrap();
        // Supersede tb-note-1 -> retires 1 slot (dead_slots = 1), active_head_vectors = 3.
        opened
            .engine
            .write(&[node_with(
                "note",
                Some("tb-note-1"),
                "tenant-b vector note one v2",
                "fixture:p0840-tb",
                InitialState::Active,
                None,
                None,
                None,
            )])
            .unwrap();
        opened.engine.drain(30_000).unwrap();
        opened.engine.close().unwrap();
    }

    path
}

#[allow(dead_code)]
pub(crate) fn retrieval_lifecycle_0840(dir: &Path) -> PathBuf {
    use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
    use fathomdb_engine::{
        ActivateStagedSourceV1, ActuationBatchV1, ActuationOperationV1, ActuationOutcomeV1,
        ArtifactRevisionId, CanonicalHash, LifecycleState, PropertyMap, PropertyValue,
        ProvenancedNodeV1, ScopePolicy, SourceDependencyRegistrationV1, SourceLocator,
        SourceRevisionId, SourceVersionId, TestEmbedderChoice, VectorRetentionMode,
    };
    use sha2::{Digest, Sha256};
    use std::sync::Arc;

    struct DeterministicEmbedder {
        dim: u32,
    }
    impl Embedder for DeterministicEmbedder {
        fn identity(&self) -> EmbedderIdentity {
            EmbedderIdentity::new(
                env!("INSPECTOR_DEFAULT_NAME"),
                env!("INSPECTOR_DEFAULT_REVISION"),
                self.dim,
            )
        }
        fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
            let mut out = vec![0.0_f32; self.dim as usize];
            let mut h: u64 = 0xcbf29ce484222325;
            for b in text.as_bytes() {
                h ^= u64::from(*b);
                h = h.wrapping_mul(0x100000001b3);
            }
            for (i, slot) in out.iter_mut().enumerate() {
                h ^= (i as u64).wrapping_add(0x9e3779b97f4a7c15);
                h = h.wrapping_mul(0x100000001b3);
                let unit = ((h >> 40) as f32) / ((1u32 << 24) as f32);
                *slot = (unit * 2.0) - 1.0;
            }
            let norm = out.iter().map(|v| v * v).sum::<f32>().sqrt();
            if norm > 0.0 {
                for v in &mut out {
                    *v /= norm;
                }
            }
            Ok(out)
        }
    }

    configure_runtime(RuntimeSqliteMode::Diagnostics).unwrap();
    let path = dir.join("retrieval-lifecycle-0840.sqlite");
    let default_dim: u32 = env!("INSPECTOR_DEFAULT_DIMENSION").parse().unwrap();
    let emb: Arc<dyn Embedder> = Arc::new(DeterministicEmbedder { dim: default_dim });
    let open_active_only = |scope_policy: ScopePolicy| {
        let mut cfg =
            EngineConfig::default().with_vector_retention(VectorRetentionMode::ActiveOnly);
        cfg.scope_policy = scope_policy;
        Engine::open_with_test_choice_and_config_for_test(
            &path,
            TestEmbedderChoice::Caller(Arc::clone(&emb)),
            cfg,
        )
        .unwrap()
    };

    let opened = open_active_only(ScopePolicy::Unscoped);
    opened.engine.configure_vector_kind_for_test("note").unwrap();
    opened.engine.configure_vector_kind_for_test("chunk").unwrap();
    opened
        .engine
        .configure_projections(
            &[
                projection_spec("parent_doc", &[ProjectionRole::Filterable], None, None, None),
                projection_spec(
                    "summary",
                    &[ProjectionRole::Searchable, ProjectionRole::Filterable],
                    Some(ProjectionFts { tokenizer: Some("unicode61".into()) }),
                    None,
                    None,
                ),
            ],
            &[],
        )
        .unwrap();

    // 1. Grouped / Collapse corpus (8 chunks across 3 `parent_doc` groups + filterable `summary`).
    let mut group_writes = Vec::new();
    for (group, count) in [("guide-alpha", 3_usize), ("guide-beta", 3), ("guide-gamma", 2)] {
        for idx in 0..count {
            let mut props = PropertyMap::new();
            props.insert("parent_doc".into(), PropertyValue::String(group.into()));
            props.insert("rank_order".into(), PropertyValue::Int(idx as i64));
            let body = serde_json::json!({
                "text": format!("beacon collapse {group} chunk {idx} retrieval signal"),
                "summary": format!("beacon {group} summary {idx}"),
                "status": if idx == 0 { "open" } else { "closed" }
            })
            .to_string();
            group_writes.push(PreparedWrite::Node {
                kind: "chunk".into(),
                body,
                source_id: SourceId::new(format!("fixture:is20:{group}")).unwrap(),
                logical_id: Some(format!("collapse:{group}:{idx}")),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: Some(props),
            });
        }
    }
    opened.engine.write(&group_writes).unwrap();

    // 2. ActiveOnly superseded vector + non-eligible rows (`memo`, `Pending`, `Deleted`).
    opened
        .engine
        .write(&[
            node_with(
                "note",
                Some("vec-sup-note"),
                "superseded vector note sentinel v1 historical",
                "fixture:is20:vec",
                InitialState::Active,
                None,
                None,
                None,
            ),
            node_with(
                "memo",
                Some("vec-nonvec-memo"),
                "non-vectorized memo v1",
                "fixture:is20:vec",
                InitialState::Active,
                None,
                None,
                None,
            ),
            node_with(
                "document",
                Some("staged-pending-parent"),
                "staged pending parent awaiting cutover",
                "fixture:is20:pending",
                InitialState::Pending,
                Some("staged for review"),
                None,
                None,
            ),
            node_with(
                "chunk",
                Some("staged-pending-chunk-1"),
                "staged pending chunk awaiting cutover",
                "fixture:is20:pending",
                InitialState::Pending,
                Some("staged chunk"),
                None,
                None,
            ),
            node_with(
                "note",
                Some("retired-deleted-node"),
                "deleted lifecycle note body",
                "fixture:is20:deleted",
                InitialState::Active,
                None,
                None,
                None,
            ),
        ])
        .unwrap();
    opened.engine.drain(30_000).unwrap();
    // Supersede vec-sup-note & vec-nonvec-memo, and transition retired-deleted-node to Deleted.
    opened
        .engine
        .write(&[
            node_with(
                "note",
                Some("vec-sup-note"),
                "superseded vector note sentinel v2 current",
                "fixture:is20:vec",
                InitialState::Active,
                None,
                None,
                None,
            ),
            node_with(
                "memo",
                Some("vec-nonvec-memo"),
                "non-vectorized memo v2",
                "fixture:is20:vec",
                InitialState::Active,
                None,
                None,
                None,
            ),
        ])
        .unwrap();
    opened.engine.transition("retired-deleted-node", LifecycleState::Deleted, None).unwrap();
    opened.engine.drain(30_000).unwrap();

    // 3. ActivateStagedSource actuation receipts (committed + refused + normal canonical put).
    let v1_body = "is20 staged parent v1 canonical body";
    let v1_digest: String =
        Sha256::digest(v1_body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let v2_body = "is20 staged parent v2 canonical body after cutover";
    let v2_digest: String =
        Sha256::digest(v2_body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    opened
        .engine
        .write(&[
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "document".into(),
                body: v1_body.into(),
                source_id: SourceId::new("fixture:is20:cutover-v1").unwrap(),
                logical_id: Some("doc:cutover-v1".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("rev:cutover-v1").unwrap(),
                    SourceVersionId::new("ver:cutover-v1").unwrap(),
                ),
            }),
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "chunk".into(),
                body: "is20 cutover v1 derived chunk".into(),
                source_id: SourceId::new("fixture:is20:cutover-v1").unwrap(),
                logical_id: Some("chunk:cutover-v1-0".into()),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: WriteProvenanceV1::derived(
                    ArtifactRevisionId::new("rev:cutover-v1-0").unwrap(),
                    SourceVersionId::new("ver:cutover-v1").unwrap(),
                    SourceRevisionId::new("rev:cutover-v1").unwrap(),
                    SourceLocator::whole_body(),
                    CanonicalHash::sha256(v1_digest).unwrap(),
                ),
            }),
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "document".into(),
                body: v2_body.into(),
                source_id: SourceId::new("fixture:is20:cutover-v2").unwrap(),
                logical_id: Some("doc:cutover-v2".into()),
                state: InitialState::Pending,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: WriteProvenanceV1::canonical(
                    ArtifactRevisionId::new("rev:cutover-v2").unwrap(),
                    SourceVersionId::new("ver:cutover-v2").unwrap(),
                ),
            }),
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "chunk".into(),
                body: "is20 cutover v2 derived chunk zero".into(),
                source_id: SourceId::new("fixture:is20:cutover-v2").unwrap(),
                logical_id: Some("chunk:cutover-v2-0".into()),
                state: InitialState::Pending,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: WriteProvenanceV1::derived(
                    ArtifactRevisionId::new("rev:cutover-v2-0").unwrap(),
                    SourceVersionId::new("ver:cutover-v2").unwrap(),
                    SourceRevisionId::new("rev:cutover-v2").unwrap(),
                    SourceLocator::whole_body(),
                    CanonicalHash::sha256(v2_digest.clone()).unwrap(),
                ),
            }),
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                kind: "chunk".into(),
                body: "is20 cutover v2 derived chunk one".into(),
                source_id: SourceId::new("fixture:is20:cutover-v2").unwrap(),
                logical_id: Some("chunk:cutover-v2-1".into()),
                state: InitialState::Pending,
                reason: None,
                valid_from: None,
                valid_until: None,
                properties: None,
                provenance: WriteProvenanceV1::derived(
                    ArtifactRevisionId::new("rev:cutover-v2-1").unwrap(),
                    SourceVersionId::new("ver:cutover-v2").unwrap(),
                    SourceRevisionId::new("rev:cutover-v2").unwrap(),
                    SourceLocator::whole_body(),
                    CanonicalHash::sha256(v2_digest).unwrap(),
                ),
            }),
        ])
        .unwrap();
    for dep in [
        SourceDependencyRegistrationV1::new("dep:is20:v1:0", "rev:cutover-v1", "rev:cutover-v1-0")
            .unwrap(),
        SourceDependencyRegistrationV1::new("dep:is20:v2:0", "rev:cutover-v2", "rev:cutover-v2-0")
            .unwrap(),
        SourceDependencyRegistrationV1::new("dep:is20:v2:1", "rev:cutover-v2", "rev:cutover-v2-1")
            .unwrap(),
    ] {
        opened.engine.register_source_dependency(dep).unwrap();
    }
    opened.engine.drain(30_000).unwrap();

    let cutover = ActuationBatchV1::new(
        "act:is20-01-cutover-v2",
        vec![ActuationOperationV1::ActivateStagedSource(
            ActivateStagedSourceV1::new("doc:cutover-v2", "rev:cutover-v2")
                .unwrap()
                .with_supersede("doc:cutover-v1", "rev:cutover-v1")
                .unwrap()
                .with_reason("is20 staged cutover")
                .with_require_embedded(true),
        )],
    )
    .unwrap();
    let r1 = opened.engine.actuate(cutover).unwrap();
    assert!(matches!(
        r1.outcome,
        ActuationOutcomeV1::Committed | ActuationOutcomeV1::CommittedClosurePending
    ));

    let refused_batch = ActuationBatchV1::new(
        "act:is20-02-refused-mismatch",
        vec![ActuationOperationV1::ActivateStagedSource(
            ActivateStagedSourceV1::new("doc:cutover-v2", "rev:wrong-staged-rev").unwrap(),
        )],
    )
    .unwrap();
    let r2 = opened.engine.actuate(refused_batch).unwrap();
    assert_eq!(r2.outcome, ActuationOutcomeV1::Refused);

    let put_batch = ActuationBatchV1::new(
        "act:is20-03-put-canonical",
        vec![ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
            kind: "document".into(),
            body: "is20 actuated canonical document".into(),
            source_id: SourceId::new("fixture:is20:actuated").unwrap(),
            logical_id: Some("doc:is20-actuated".into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
            provenance: WriteProvenanceV1::canonical(
                ArtifactRevisionId::new("rev:is20-actuated-r1").unwrap(),
                SourceVersionId::new("ver:is20-actuated-v1").unwrap(),
            ),
        })],
    )
    .unwrap();
    let r3 = opened.engine.actuate(put_batch).unwrap();
    assert_eq!(r3.outcome, ActuationOutcomeV1::Committed);

    // 4. High-fanout parent with 215 derived chunks (> 210) + 215 registered source dependencies.
    let fanout_body = "is20 fanout parent canonical source with 215 derived children";
    let fanout_digest: String =
        Sha256::digest(fanout_body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let mut fanout_writes = Vec::with_capacity(216);
    fanout_writes.push(PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
        kind: "document".into(),
        body: fanout_body.into(),
        source_id: SourceId::new("fixture:is20:fanout").unwrap(),
        logical_id: Some("doc:fanout-parent".into()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
        provenance: WriteProvenanceV1::canonical(
            ArtifactRevisionId::new("rev:fanout-parent-r1").unwrap(),
            SourceVersionId::new("ver:fanout-parent-v1").unwrap(),
        ),
    }));
    for i in 0..215_usize {
        fanout_writes.push(PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
            kind: "memo".into(),
            body: format!("fanout derived chunk {i:03}"),
            source_id: SourceId::new("fixture:is20:fanout").unwrap(),
            logical_id: Some(format!("chunk:fanout-{i:03}")),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: None,
            provenance: WriteProvenanceV1::derived(
                ArtifactRevisionId::new(format!("rev:fanout-chunk-{i:03}")).unwrap(),
                SourceVersionId::new("ver:fanout-parent-v1").unwrap(),
                SourceRevisionId::new("rev:fanout-parent-r1").unwrap(),
                SourceLocator::whole_body(),
                CanonicalHash::sha256(fanout_digest.clone()).unwrap(),
            ),
        }));
    }
    opened.engine.write(&fanout_writes).unwrap();
    for i in 0..215_usize {
        opened
            .engine
            .register_source_dependency(
                SourceDependencyRegistrationV1::new(
                    format!("dep:fanout:{i:03}"),
                    "rev:fanout-parent-r1",
                    format!("rev:fanout-chunk-{i:03}"),
                )
                .unwrap(),
            )
            .unwrap();
    }
    opened.engine.drain(30_000).unwrap();
    opened.engine.close().unwrap();

    path
}

#[allow(dead_code)]
pub(crate) fn diagnostics_deep_0840(dir: &Path) -> PathBuf {
    use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
    use fathomdb_engine::{
        ArtifactRevisionId, CanonicalHash, LifecycleState, PropertyMap, PropertyValue,
        ProvenancedNodeV1, ScopePolicy, SourceDependencyRegistrationV1, SourceLocator,
        SourceRevisionId, SourceVersionId, TestEmbedderChoice, VectorRetentionMode,
    };
    use sha2::{Digest, Sha256};
    use std::sync::Arc;

    struct OrthogonalEmbedder {
        dim: u32,
    }
    impl Embedder for OrthogonalEmbedder {
        fn identity(&self) -> EmbedderIdentity {
            EmbedderIdentity::new(
                env!("INSPECTOR_DEFAULT_NAME"),
                env!("INSPECTOR_DEFAULT_REVISION"),
                self.dim,
            )
        }
        fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
            let dim = self.dim as usize;
            let mut out = vec![0.0_f32; dim];
            let mut h: u64 = 0xcbf29ce484222325;
            for b in text.as_bytes() {
                h ^= u64::from(*b);
                h = h.wrapping_mul(0x100000001b3);
            }
            for (i, slot) in out.iter_mut().enumerate() {
                h ^= (i as u64).wrapping_add(0x9e3779b97f4a7c15);
                h = h.wrapping_mul(0x100000001b3);
                let unit = ((h >> 40) as f32) / ((1u32 << 24) as f32);
                *slot = (unit * 2.0) - 1.0;
            }
            // Add directional bias for distinct clusters so Hamming & exact L2 show clear separation.
            if text.contains("cluster-alpha") && dim >= 8 {
                out[0] += 3.0;
                out[1] += 2.0;
            } else if text.contains("cluster-beta") && dim >= 8 {
                out[2] += 3.0;
                out[3] -= 2.0;
            } else if text.contains("cluster-gamma") && dim >= 8 {
                out[4] -= 3.0;
                out[5] += 2.5;
            }
            let norm = out.iter().map(|v| v * v).sum::<f32>().sqrt();
            if norm > 0.0 {
                for v in &mut out {
                    *v /= norm;
                }
            }
            Ok(out)
        }
    }

    configure_runtime(RuntimeSqliteMode::Diagnostics).unwrap();
    let path = dir.join("diagnostics-deep-0840.sqlite");
    let default_dim: u32 = env!("INSPECTOR_DEFAULT_DIMENSION").parse().unwrap();
    let emb: Arc<dyn Embedder> = Arc::new(OrthogonalEmbedder { dim: default_dim });
    let open_scoped = |scope_policy: ScopePolicy| {
        let mut cfg =
            EngineConfig::default().with_vector_retention(VectorRetentionMode::AllRevisions);
        cfg.scope_policy = scope_policy;
        Engine::open_with_test_choice_and_config_for_test(
            &path,
            TestEmbedderChoice::Caller(Arc::clone(&emb)),
            cfg,
        )
        .unwrap()
    };

    let opened = open_scoped(ScopePolicy::Unscoped);
    opened.engine.configure_vector_kind_for_test("doc").unwrap();
    opened.engine.configure_vector_kind_for_test("note").unwrap();
    opened
        .engine
        .configure_projections(
            &[
                projection_spec(
                    "category",
                    &[ProjectionRole::Filterable, ProjectionRole::Searchable],
                    Some(ProjectionFts { tokenizer: Some("unicode61".into()) }),
                    None,
                    None,
                ),
                projection_spec("priority", &[ProjectionRole::Filterable], None, None, None),
                projection_spec("score", &[ProjectionRole::Filterable], None, None, None),
                projection_spec("verified", &[ProjectionRole::Filterable], None, None, None),
                ProjectionSpec {
                    name: "weight".into(),
                    roles: [ProjectionRole::Filterable].into_iter().collect(),
                    fts: None,
                    vector: None,
                    source: None,
                    entity_class: PropertyEntityClass::Edge,
                },
            ],
            &[],
        )
        .unwrap();

    // 1. Active vectorized `doc` nodes with diverse typed Filterable properties (nodes for distributions, predicates, vector_stage_compare, PCA, FTS).
    let specs: &[(&str, &str, &str, i64, f64, bool, &str)] = &[
        ("doc:a1", "cluster-alpha signal one", "alpha", 10, 9.5, true, "open"),
        ("doc:a2", "cluster-alpha signal two", "alpha", 8, 8.25, true, "open"),
        ("doc:a3", "cluster-alpha signal three", "alpha", 5, 5.0, false, "closed"),
        ("doc:b1", "cluster-beta telemetry one", "beta", 7, 7.5, true, "open"),
        ("doc:b2", "cluster-beta telemetry two", "beta", 3, 2.5, false, "closed"),
        ("doc:g1", "cluster-gamma archive one", "gamma", 1, 1.25, true, "open"),
    ];
    let mut writes = Vec::new();
    for &(id, text, cat, prio, score, verified, status) in specs {
        let mut props = PropertyMap::new();
        props.insert("category".into(), PropertyValue::String(cat.into()));
        props.insert("priority".into(), PropertyValue::Int(prio));
        props.insert("score".into(), PropertyValue::Float(score));
        props.insert("verified".into(), PropertyValue::Bool(verified));
        let body = serde_json::json!({
            "text": text,
            "category": cat,
            "status": status
        })
        .to_string();
        writes.push(PreparedWrite::Node {
            kind: "doc".into(),
            body,
            source_id: SourceId::new("fixture:is30:main").unwrap(),
            logical_id: Some(id.into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(props),
        });
    }
    // One node without `priority` (to test `Ne` on missing key => false)
    let mut no_prio_props = PropertyMap::new();
    no_prio_props.insert("category".into(), PropertyValue::String("delta".into()));
    no_prio_props.insert("verified".into(), PropertyValue::Bool(false));
    writes.push(PreparedWrite::Node {
        kind: "note".into(),
        body: serde_json::json!({
            "text": "cluster-gamma note missing priority",
            "category": "delta",
            "status": "open"
        })
        .to_string(),
        source_id: SourceId::new("fixture:is30:main").unwrap(),
        logical_id: Some("note:no-prio".into()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: Some(no_prio_props),
    });

    // Provenanced canonical + derived node + source dependency (for provenance integrity probes)
    let prov_body = serde_json::json!({"text": "cluster-alpha provenanced source", "category": "alpha", "status": "open"}).to_string();
    let prov_digest: String =
        Sha256::digest(prov_body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    writes.push(PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
        kind: "doc".into(),
        body: prov_body,
        source_id: SourceId::new("fixture:is30:prov").unwrap(),
        logical_id: Some("doc:prov-src".into()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
        provenance: WriteProvenanceV1::canonical(
            ArtifactRevisionId::new("rev:is30-src-r1").unwrap(),
            SourceVersionId::new("ver:is30-src-v1").unwrap(),
        ),
    }));
    writes.push(PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
        kind: "note".into(),
        body: serde_json::json!({"text": "cluster-beta provenanced derived", "category": "beta", "status": "open"}).to_string(),
        source_id: SourceId::new("fixture:is30:prov").unwrap(),
        logical_id: Some("note:prov-der".into()),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties: None,
        provenance: WriteProvenanceV1::derived(
            ArtifactRevisionId::new("rev:is30-der-r1").unwrap(),
            SourceVersionId::new("ver:is30-src-v1").unwrap(),
            SourceRevisionId::new("rev:is30-src-r1").unwrap(),
            SourceLocator::whole_body(),
            CanonicalHash::sha256(prov_digest).unwrap(),
        ),
    }));

    opened.engine.write(&writes).unwrap();
    opened
        .engine
        .register_source_dependency(
            SourceDependencyRegistrationV1::new("dep:is30:1", "rev:is30-src-r1", "rev:is30-der-r1")
                .unwrap(),
        )
        .unwrap();

    // 2. Versioned node (v1 superseded, v2 active) for stored FTS history & lifecycle facets.
    let mut ver_v1_props = PropertyMap::new();
    ver_v1_props.insert("category".into(), PropertyValue::String("legacy".into()));
    ver_v1_props.insert("priority".into(), PropertyValue::Int(2));
    opened
        .engine
        .write(&[PreparedWrite::Node {
            kind: "doc".into(),
            body: serde_json::json!({
                "text": "historical superseded phrase vintage-v1",
                "category": "legacy",
                "status": "draft"
            })
            .to_string(),
            source_id: SourceId::new("fixture:is30:history").unwrap(),
            logical_id: Some("doc:versioned".into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(ver_v1_props),
        }])
        .unwrap();
    let mut ver_v2_props = PropertyMap::new();
    ver_v2_props.insert("category".into(), PropertyValue::String("current".into()));
    ver_v2_props.insert("priority".into(), PropertyValue::Int(9));
    opened
        .engine
        .write(&[PreparedWrite::Node {
            kind: "doc".into(),
            body: serde_json::json!({
                "text": "current active phrase modern-v2",
                "category": "current",
                "status": "published"
            })
            .to_string(),
            source_id: SourceId::new("fixture:is30:history").unwrap(),
            logical_id: Some("doc:versioned".into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(ver_v2_props),
        }])
        .unwrap();

    // 3. Deleted inactive node (for D-01 `--no-show-inactive` tests across all IS-30 views).
    let mut del_props = PropertyMap::new();
    del_props.insert("category".into(), PropertyValue::String("secret-deleted".into()));
    del_props.insert("priority".into(), PropertyValue::Int(99));
    opened
        .engine
        .write(&[PreparedWrite::Node {
            kind: "note".into(),
            body: serde_json::json!({
                "text": "cluster-alpha confidential-deleted-sentinel",
                "category": "secret-deleted",
                "status": "archived"
            })
            .to_string(),
            source_id: SourceId::new("fixture:is30:deleted").unwrap(),
            logical_id: Some("note:inactive-deleted".into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(del_props),
        }])
        .unwrap();
    opened.engine.drain(30_000).unwrap();
    opened.engine.transition("note:inactive-deleted", LifecycleState::Deleted, None).unwrap();

    // 4. Edges with bodies & Filterable `weight` property (for Edge distributions, predicates, search_index_edges).
    let mut e1_props = PropertyMap::new();
    e1_props.insert("weight".into(), PropertyValue::Float(0.9));
    let mut e2_props = PropertyMap::new();
    e2_props.insert("weight".into(), PropertyValue::Float(0.2));
    opened
        .engine
        .write(&[
            PreparedWrite::Edge {
                from: "doc:a1".into(),
                to: "doc:a2".into(),
                kind: "relates".into(),
                body: Some("strong link alpha one to two".into()),
                source_id: SourceId::new("fixture:is30:edges").unwrap(),
                logical_id: Some("edge:a1-a2".into()),
                t_valid: None,
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: Some(e1_props),
            },
            PreparedWrite::Edge {
                from: "doc:b1".into(),
                to: "doc:g1".into(),
                kind: "mentions".into(),
                body: Some("weak link beta to gamma".into()),
                source_id: SourceId::new("fixture:is30:edges").unwrap(),
                logical_id: Some("edge:b1-g1".into()),
                t_valid: None,
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: Some(e2_props),
            },
        ])
        .unwrap();
    opened.engine.drain(30_000).unwrap();
    opened.engine.close().unwrap();

    // 5. Secondary scope `"scope-beta"` node (for scoped redaction & multi-scope facet checks).
    let beta_opened = open_scoped(ScopePolicy::single("scope-beta"));
    let mut beta_props = PropertyMap::new();
    beta_props.insert("category".into(), PropertyValue::String("scoped".into()));
    beta_props.insert("priority".into(), PropertyValue::Int(4));
    beta_opened
        .engine
        .write(&[PreparedWrite::Node {
            kind: "doc".into(),
            body: serde_json::json!({
                "text": "scope-beta isolated record",
                "category": "scoped",
                "status": "open"
            })
            .to_string(),
            source_id: SourceId::new("fixture:is30:scope-beta").unwrap(),
            logical_id: Some("doc:scope-beta-1".into()),
            state: InitialState::Active,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(beta_props),
        }])
        .unwrap();
    beta_opened.engine.drain(30_000).unwrap();
    beta_opened.engine.close().unwrap();

    path
}
