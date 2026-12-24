//! Slice 40 (`READ-CATALOG-AND-F3-PREDICATES`, ADR #111 + ADR #112) real-DB
//! integration, property-based, and differential SQL oracle tests.

use std::collections::BTreeSet;

use fathomdb_engine::{
    decode_graph_expand_request_v1, encode_graph_expand_request_v1, ArtifactRevisionId,
    CanonicalHash, CatalogV1, CollapseOptions, EmbedderChoice, Engine, EngineConfig, EngineError,
    EvidenceResolveRequestV1, EvidenceSearchRequestV1, Filter, FrozenReadErrorReason,
    GraphEvidenceResolveRequestV1, GraphExpandRequestV1, GraphExpansionErrorReasonV1,
    GraphReadContextV1, GraphSeedV1, IdSpace, InitialState, PageRequestV1, PreparedWrite,
    ProjectionFts, ProjectionRole, ProjectionSpec, PropertyComparisonOp, PropertyEntityClass,
    PropertyMap, PropertyPredicate, PropertyValue, ProvenancedEdgeV1, ProvenancedNodeV1,
    ReadContextV1, ReadView, ScopePolicy, SearchFilter, SourceId, SourceLocator, SourceRevisionId,
    SourceVersionId, TraversalDirection, WriteProvenanceV1,
};
use proptest::prelude::*;
use sha2::{Digest, Sha256};
use tempfile::tempdir;

fn sha256_hex(body: &str) -> String {
    Sha256::digest(body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn open_test_engine(dir: &tempfile::TempDir, name: &str) -> Engine {
    let path = dir.path().join(name);
    Engine::open(&path).expect("open test engine").engine
}

fn open_scoped_engine(dir: &tempfile::TempDir, name: &str, scope: ScopePolicy) -> Engine {
    let path = dir.path().join(name);
    let config = EngineConfig::default().with_scope_policy(scope);
    Engine::open_with_choice_and_config(&path, EmbedderChoice::None, config)
        .expect("open scoped engine")
        .engine
}

fn prop_map(entries: impl IntoIterator<Item = (&'static str, PropertyValue)>) -> PropertyMap {
    entries.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

fn make_node(
    kind: &str,
    body: &str,
    logical_id: &str,
    properties: Option<PropertyMap>,
) -> PreparedWrite {
    PreparedWrite::Node {
        kind: kind.into(),
        body: body.into(),
        logical_id: Some(logical_id.into()),
        source_id: SourceId::new(format!("src:{logical_id}")).unwrap(),
        state: InitialState::Active,
        reason: None,
        valid_from: None,
        valid_until: None,
        properties,
    }
}

fn make_edge(
    kind: &str,
    from_id: &str,
    to_id: &str,
    body: &str,
    logical_id: &str,
    properties: Option<PropertyMap>,
) -> PreparedWrite {
    PreparedWrite::Edge {
        kind: kind.into(),
        from: from_id.into(),
        to: to_id.into(),
        body: Some(body.into()),
        logical_id: Some(logical_id.into()),
        source_id: SourceId::new(format!("src:{logical_id}")).unwrap(),
        confidence: None,
        t_valid: None,
        t_invalid: None,
        extractor_model_id: None,
        temporal_fallback: None,
        properties,
    }
}

fn make_filter(kind: Option<&str>, preds: Vec<PropertyPredicate>) -> SearchFilter {
    let mut filter = SearchFilter::default();
    filter.kind = kind.map(str::to_string);
    filter.property_predicates = preds;
    filter
}

fn configure_node_filterable(engine: &Engine, keys: &[&str]) {
    let specs: Vec<ProjectionSpec> = keys
        .iter()
        .map(|key| ProjectionSpec {
            name: (*key).to_string(),
            entity_class: PropertyEntityClass::Node,
            roles: BTreeSet::from([ProjectionRole::Filterable]),
            fts: None,
            vector: None,
            source: None,
        })
        .collect();
    engine.configure_projections(&specs, &[]).expect("configure node filterable projections");
}

fn eval_reference_oracle(props: Option<&PropertyMap>, pred: &PropertyPredicate) -> bool {
    match pred {
        PropertyPredicate::Compare { key, op, value } => {
            let Some(lhs) = props.and_then(|m| m.get(key)) else {
                return false;
            };
            let cmp_ord = |ord: std::cmp::Ordering| match op {
                PropertyComparisonOp::Eq => ord == std::cmp::Ordering::Equal,
                PropertyComparisonOp::Ne => ord != std::cmp::Ordering::Equal,
                PropertyComparisonOp::Lt => ord == std::cmp::Ordering::Less,
                PropertyComparisonOp::Lte => ord != std::cmp::Ordering::Greater,
                PropertyComparisonOp::Gt => ord == std::cmp::Ordering::Greater,
                PropertyComparisonOp::Gte => ord != std::cmp::Ordering::Less,
            };
            match (lhs, value) {
                (PropertyValue::String(a), PropertyValue::String(b)) => cmp_ord(a.cmp(b)),
                (PropertyValue::Bool(a), PropertyValue::Bool(b)) => match op {
                    PropertyComparisonOp::Eq => a == b,
                    PropertyComparisonOp::Ne => a != b,
                    _ => false,
                },
                (PropertyValue::Int(a), PropertyValue::Int(b)) => cmp_ord(a.cmp(b)),
                (PropertyValue::Float(a), PropertyValue::Float(b)) => {
                    a.is_finite() && b.is_finite() && a.partial_cmp(b).is_some_and(cmp_ord)
                }
                (PropertyValue::Int(i), PropertyValue::Float(f)) => {
                    cmp_i64_f64_ref(*i, *f).is_some_and(cmp_ord)
                }
                (PropertyValue::Float(f), PropertyValue::Int(i)) => {
                    cmp_i64_f64_ref(*i, *f).map(std::cmp::Ordering::reverse).is_some_and(cmp_ord)
                }
                _ => false,
            }
        }
        PropertyPredicate::In { key, values } => values.iter().any(|v| {
            eval_reference_oracle(
                props,
                &PropertyPredicate::compare(key.clone(), PropertyComparisonOp::Eq, v.clone()),
            )
        }),
        PropertyPredicate::And(children) => {
            children.iter().all(|child| eval_reference_oracle(props, child))
        }
        PropertyPredicate::Or(children) => {
            children.iter().any(|child| eval_reference_oracle(props, child))
        }
    }
}

fn cmp_i64_f64_ref(i: i64, f: f64) -> Option<std::cmp::Ordering> {
    if !f.is_finite() {
        return None;
    }
    const TWO_POW_63_F64: f64 = 9_223_372_036_854_775_808.0;
    if f >= TWO_POW_63_F64 {
        return Some(std::cmp::Ordering::Less);
    }
    if f < -TWO_POW_63_F64 {
        return Some(std::cmp::Ordering::Greater);
    }
    if f == -TWO_POW_63_F64 {
        return Some(i.cmp(&i64::MIN));
    }
    let trunc = f.trunc();
    let t = trunc as i64;
    if f == trunc {
        Some(i.cmp(&t))
    } else if f > trunc {
        Some(if i <= t { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater })
    } else {
        Some(if i < t { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater })
    }
}

static CATALOG_HOOK_LOCK: std::sync::RwLock<()> = std::sync::RwLock::new(());

#[test]
fn read_catalog_rw_and_open_readonly_snapshot_parity() {
    let _hook_read = CATALOG_HOOK_LOCK.read().unwrap();
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("catalog_rw_ro.sqlite");
    let engine = Engine::open(&db_path).unwrap().engine;
    configure_node_filterable(&engine, &["status", "score"]);

    engine
        .write(&[
            make_node(
                "note",
                "alpha note",
                "n1",
                Some(prop_map([("status", PropertyValue::String("open".into()))])),
            ),
            make_node(
                "note",
                "beta note",
                "n2",
                Some(prop_map([("score", PropertyValue::Int(42))])),
            ),
            make_node("person", "alice", "p1", None),
            make_edge("mentions", "n1", "p1", "n1 mentions p1", "e1", None),
        ])
        .unwrap();

    let rw_cat: CatalogV1 = engine.read_catalog().expect("read_catalog on RW handle");
    assert_eq!(rw_cat.schema_version, 1);
    assert_eq!(rw_cat.db_schema_version, 41);
    assert!(rw_cat.exact);
    assert!(!rw_cat.time_capped);
    assert!(rw_cat.collections_complete);
    assert!(rw_cat.projections_complete);
    assert!(rw_cat.kinds_complete);
    assert!(rw_cat.edge_kinds_complete);
    assert!(rw_cat.property_keys_complete);
    assert!(rw_cat.operational_groups_complete);
    assert_eq!(rw_cat.namespace_counts.nodes, 3);
    assert_eq!(rw_cat.namespace_counts.edges, 1);
    assert!(rw_cat.namespace_counts.nodes_exact);
    assert!(rw_cat.namespace_counts.edges_exact);
    assert_eq!(rw_cat.kinds.len(), 2);
    assert_eq!(rw_cat.kinds[0].kind, "note");
    assert_eq!(rw_cat.kinds[0].count, 2);
    assert_eq!(rw_cat.kinds[1].kind, "person");
    assert_eq!(rw_cat.kinds[1].count, 1);
    assert_eq!(rw_cat.edge_kinds.len(), 1);
    assert_eq!(rw_cat.edge_kinds[0].kind, "mentions");
    assert_eq!(rw_cat.edge_kinds[0].count, 1);
    assert_eq!(rw_cat.property_keys.len(), 2);
    assert!(rw_cat.property_keys.iter().all(|k| k.declared_filterable && !k.declared_searchable));
    assert_eq!(rw_cat.projections.len(), 2);
    assert!(rw_cat.projections.iter().all(|p| p.roles == vec![ProjectionRole::Filterable]));

    // Open read-only alongside the active writer and assert identical catalog.
    let ro = Engine::open_readonly(&db_path).expect("open_readonly").engine;
    let ro_cat = ro.read_catalog().expect("read_catalog on RO handle");
    assert_eq!(ro_cat, rw_cat);
}

#[test]
fn read_catalog_truncates_over_200_kinds_and_preview_bytes_truthfully() {
    let _hook_read = CATALOG_HOOK_LOCK.read().unwrap();
    let dir = tempdir().unwrap();
    let engine = open_test_engine(&dir, "catalog_trunc.sqlite");
    let mut batch = Vec::with_capacity(205);
    for i in 0..205 {
        batch.push(make_node(
            &format!("kind_{i:04}"),
            &format!("body {i}"),
            &format!("lid_{i:04}"),
            None,
        ));
    }
    engine.write(&batch).unwrap();

    let cat = engine.read_catalog().unwrap();
    assert!(!cat.exact);
    assert!(!cat.kinds_complete);
    assert_eq!(cat.kinds.len(), 200);
    assert_eq!(cat.namespace_counts.nodes, 205);
    assert!(cat.namespace_counts.nodes_exact);
    assert!(cat.kinds.iter().all(|k| !k.exact));

    // Also test UTF-8-safe 4096-byte name preview truncation.
    let dir2 = tempdir().unwrap();
    let engine2 = open_test_engine(&dir2, "catalog_preview.sqlite");
    let long_kind = "é".repeat(2500); // 5000 UTF-8 bytes (> 4096)
    engine2.write(&[make_node(&long_kind, "long kind body", "long1", None)]).unwrap();
    let cat2 = engine2.read_catalog().unwrap();
    assert!(!cat2.exact);
    assert!(!cat2.kinds_complete);
    assert_eq!(cat2.kinds.len(), 1);
    assert!(!cat2.kinds[0].name_complete);
    assert!(cat2.kinds[0].kind.len() <= 4096);
    assert!(cat2.kinds[0].kind.is_char_boundary(cat2.kinds[0].kind.len()));
}

#[test]
fn read_catalog_d01_scope_nondisclosure_and_erasure_audit_exclusion() {
    let _hook_read = CATALOG_HOOK_LOCK.read().unwrap();
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("catalog_scope_erasure.sqlite");

    {
        let eng_a = open_scoped_engine(
            &dir,
            "catalog_scope_erasure.sqlite",
            ScopePolicy::single("tenant_a"),
        );
        eng_a
            .write(&[
                make_node("alpha_only_kind", "alpha secret", "a1", None),
                PreparedWrite::Node {
                    kind: "inactive_kind".into(),
                    body: "pending body".into(),
                    logical_id: Some("a_pending".into()),
                    source_id: SourceId::new("src:a_pending").unwrap(),
                    state: InitialState::Pending,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: None,
                },
                PreparedWrite::Node {
                    kind: "expired_kind".into(),
                    body: "expired body".into(),
                    logical_id: Some("a_exp".into()),
                    source_id: SourceId::new("src:a_exp").unwrap(),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: Some(1),
                    valid_until: Some(2),
                    properties: None,
                },
            ])
            .unwrap();
    }
    {
        let eng_b = open_scoped_engine(
            &dir,
            "catalog_scope_erasure.sqlite",
            ScopePolicy::single("tenant_b"),
        );
        eng_b.write(&[make_node("beta_secret_kind", "beta secret", "b1", None)]).unwrap();
    }

    // Measure baseline examined count before injecting sensitive audit/erasure rows.
    let baseline_examined = {
        let eng_a = open_scoped_engine(
            &dir,
            "catalog_scope_erasure.sqlite",
            ScopePolicy::single("tenant_a"),
        );
        eng_a.read_catalog().unwrap().bounds.examined
    };

    // Inject rows directly into sensitive engine-owned collections to verify
    // zero leakage in namespace_counts, bounds.examined, and payload_available.
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        for (coll, kind) in [
            ("erasure_pending_redaction", "latest_state"),
            ("excise_source_audit", "append_only_log"),
            ("excise_record_audit", "append_only_log"),
        ] {
            conn.execute(
                "INSERT OR IGNORE INTO operational_collections(name, kind, schema_json, retention_json, format_version, created_at)
                 VALUES(?1, ?2, '{}', '{}', 1, 100)",
                rusqlite::params![coll, kind],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO operational_state(collection_name, record_key, payload_json, schema_id, write_cursor, scope)
             VALUES('erasure_pending_redaction', 'rk1', '{}', NULL, 9001, 'tenant_a')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO operational_mutations(collection_name, record_key, op_kind, payload_json, schema_id, write_cursor, scope)
             VALUES('excise_source_audit', 'rk2', 'append', '{}', NULL, 9002, 'tenant_a')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO operational_mutations(collection_name, record_key, op_kind, payload_json, schema_id, write_cursor, scope)
             VALUES('excise_record_audit', 'rk3', 'append', '{}', NULL, 9003, 'tenant_a')",
            [],
        )
        .unwrap();
    }

    let eng_a =
        open_scoped_engine(&dir, "catalog_scope_erasure.sqlite", ScopePolicy::single("tenant_a"));
    let cat_a = eng_a.read_catalog().unwrap();
    assert!(cat_a.exact);
    assert_eq!(cat_a.bounds.examined, baseline_examined);
    assert_eq!(cat_a.namespace_counts.nodes, 1);
    assert_eq!(cat_a.kinds.len(), 1);
    assert_eq!(cat_a.kinds[0].kind, "alpha_only_kind");
    assert!(!cat_a.kinds.iter().any(|k| k.kind == "beta_secret_kind"));
    assert!(!cat_a.kinds.iter().any(|k| k.kind == "inactive_kind"));
    assert!(!cat_a.kinds.iter().any(|k| k.kind == "expired_kind"));

    assert_eq!(cat_a.namespace_counts.operational_state_entries, 0);
    assert_eq!(cat_a.namespace_counts.operational_mutation_entries, 0);
    assert!(cat_a.namespace_counts.operational_state_exact);
    assert!(cat_a.namespace_counts.operational_mutations_exact);
    for sensitive in ["erasure_pending_redaction", "excise_source_audit", "excise_record_audit"] {
        let entry = cat_a
            .operational_collections
            .iter()
            .find(|c| c.name == sensitive)
            .expect("sensitive collection declared");
        assert!(entry.engine_owned);
        assert!(!entry.payload_available);
        assert_eq!(entry.scoped_entry_count, None);
        assert!(entry.count_exact);
    }
}

#[cfg(feature = "test-hooks")]
#[test]
fn read_catalog_respects_wall_clock_row_cap_and_byte_budget_hooks() {
    let _hook_write = CATALOG_HOOK_LOCK.write().unwrap();
    let dir = tempdir().unwrap();
    let engine = open_test_engine(&dir, "catalog_hooks.sqlite");
    engine
        .write(&[
            make_node("note_a", "body a", "d1", None),
            make_node("note_b", "body b", "d2", None),
            make_node("note_c", "body c", "d3", None),
        ])
        .unwrap();

    // 1. Deterministic deadline cutoff.
    {
        let _guard = fathomdb_engine::set_catalog_work_deadline_ms_for_test(Some(0));
        let cat = engine.read_catalog().unwrap();
        assert!(cat.time_capped);
        assert!(!cat.exact);
    }

    // 2. Row-scan cap cutoff (cap = 2 across 3 nodes).
    {
        let _guard = fathomdb_engine::set_catalog_row_scan_cap_for_test(Some(2));
        let cat = engine.read_catalog().unwrap();
        assert!(!cat.exact);
        assert!(!cat.kinds_complete);
        assert!(!cat.namespace_counts.nodes_exact);
        assert_eq!(cat.bounds.examined, 2);
        assert_eq!(cat.namespace_counts.nodes, 2);
    }

    // 3. Response byte budget cutoff.
    {
        let _guard = fathomdb_engine::set_catalog_response_byte_cap_for_test(Some(65_540));
        let cat = engine.read_catalog().unwrap();
        assert!(!cat.exact);
        assert!(!cat.collections_complete || !cat.kinds_complete);
    }
}

#[test]
fn f3_bounds_framing_and_fail_closed_validation() {
    let dir = tempdir().unwrap();
    let engine = open_test_engine(&dir, "f3_bounds.sqlite");
    configure_node_filterable(&engine, &["tag", "num", "flag"]);

    let cmp_a = PropertyPredicate::compare(
        "tag",
        PropertyComparisonOp::Eq,
        PropertyValue::String("a".into()),
    );
    let cmp_b = PropertyPredicate::compare(
        "tag",
        PropertyComparisonOp::Eq,
        PropertyValue::String("b".into()),
    );
    let pinned_view = ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() };
    let ctx_simple = ReadContextV1 {
        schema_version: 1,
        view: pinned_view,
        eligibility: make_filter(None, vec![cmp_a.clone()]),
    };
    let frozen_simple = engine.freeze_read_context(&ctx_simple).unwrap();
    assert!(frozen_simple.token.len() <= 1024);

    // 0x50 0x02 canonical equivalence: In([b, a, a]) == In([a, b]) and Or(a, b) == Or(b, a).
    let in_1 = PropertyPredicate::in_list(
        "tag",
        vec![
            PropertyValue::String("b".into()),
            PropertyValue::String("a".into()),
            PropertyValue::String("a".into()),
        ],
    );
    let in_2 = PropertyPredicate::in_list(
        "tag",
        vec![PropertyValue::String("a".into()), PropertyValue::String("b".into())],
    );
    let f_in1 = engine
        .freeze_read_context(&ReadContextV1 {
            schema_version: 1,
            view: pinned_view,
            eligibility: make_filter(None, vec![in_1]),
        })
        .unwrap();
    let f_in2 = engine
        .freeze_read_context(&ReadContextV1 {
            schema_version: 1,
            view: pinned_view,
            eligibility: make_filter(None, vec![in_2]),
        })
        .unwrap();
    assert!(f_in1.token.len() <= 1024);
    assert_eq!(f_in1.token, f_in2.token);

    // Top-level [P, P] hashes identically to [P] under 0x50 0x02, and Or(a,b) == Or(b,a).
    let f_or1 = engine
        .freeze_read_context(&ReadContextV1 {
            schema_version: 1,
            view: pinned_view,
            eligibility: make_filter(
                None,
                vec![PropertyPredicate::or(vec![cmp_a.clone(), cmp_b.clone()])],
            ),
        })
        .unwrap();
    let f_or2 = engine
        .freeze_read_context(&ReadContextV1 {
            schema_version: 1,
            view: pinned_view,
            eligibility: make_filter(
                None,
                vec![
                    PropertyPredicate::or(vec![cmp_b.clone(), cmp_a.clone()]),
                    PropertyPredicate::or(vec![cmp_a.clone(), cmp_b.clone()]),
                ],
            ),
        })
        .unwrap();
    assert_eq!(f_or1.token, f_or2.token);

    // Distinct And vs Or must diverge, and scalar-type tags (Int(1) vs Float(1.0) vs Bool(true) vs String("1")) must diverge.
    let f_and = engine
        .freeze_read_context(&ReadContextV1 {
            schema_version: 1,
            view: pinned_view,
            eligibility: make_filter(
                None,
                vec![PropertyPredicate::and(vec![cmp_a.clone(), cmp_b.clone()])],
            ),
        })
        .unwrap();
    assert_ne!(f_or1.token, f_and.token);
    let type_tokens: BTreeSet<String> = [
        PropertyPredicate::in_list("tag", vec![PropertyValue::Int(1)]),
        PropertyPredicate::in_list("tag", vec![PropertyValue::Float(1.0)]),
        PropertyPredicate::in_list("tag", vec![PropertyValue::Bool(true)]),
        PropertyPredicate::in_list("tag", vec![PropertyValue::String("1".into())]),
        PropertyPredicate::compare("tag", PropertyComparisonOp::Eq, PropertyValue::Int(1)),
    ]
    .into_iter()
    .map(|pred| {
        engine
            .freeze_read_context(&ReadContextV1 {
                schema_version: 1,
                view: pinned_view,
                eligibility: make_filter(None, vec![pred]),
            })
            .unwrap()
            .token
    })
    .collect();
    assert_eq!(
        type_tokens.len(),
        5,
        "distinct scalar types and Compare vs In must produce distinct frozen tokens"
    );

    // Fail-closed validation in freeze_read_context (before encoding).
    let bad_preds = vec![
        PropertyPredicate::in_list("tag", vec![]),
        PropertyPredicate::in_list("tag", vec![PropertyValue::Int(1), PropertyValue::Float(1.0)]),
        PropertyPredicate::in_list("tag", (0..65).map(|_| PropertyValue::Int(1)).collect()),
        PropertyPredicate::or(vec![]),
        PropertyPredicate::and(vec![]),
        PropertyPredicate::or(vec![cmp_a.clone(); 9]),
        PropertyPredicate::and(vec![cmp_a.clone(); 9]),
        // Depth 3: Or -> And -> Or -> Compare
        PropertyPredicate::or(vec![PropertyPredicate::and(vec![PropertyPredicate::or(vec![
            cmp_a.clone(),
        ])])]),
    ];
    for bad in bad_preds {
        let ctx = ReadContextV1 {
            schema_version: 1,
            view: ReadView::default(),
            eligibility: make_filter(None, vec![bad.clone()]),
        };
        let err = engine.freeze_read_context(&ctx).unwrap_err();
        match err {
            EngineError::FrozenRead(fe) => {
                assert_eq!(fe.reason, FrozenReadErrorReason::ContextInvalid);
                assert_eq!(fe.field_path, "/eligibility/propertyPredicates");
            }
            other => panic!("expected FrozenRead ContextInvalid for {bad:?}, got {other:?}"),
        }
    }

    // > 512 total raw bind values fails closed (9 * 60 = 540 > 512, only 9 leaves <= 64).
    let over_binds: Vec<PropertyPredicate> = (0..9)
        .map(|_| PropertyPredicate::in_list("num", (0..60).map(PropertyValue::Int).collect()))
        .collect();
    let err = engine
        .search_text_only_filtered(
            "alpha",
            Some(make_filter(None, over_binds)),
            &ReadView::default(),
            10,
        )
        .unwrap_err();
    assert!(matches!(err, EngineError::InvalidFilter { .. }), "got {err:?}");

    // Wire JSON codec round-trip & unknown/mixed key refusal for GraphExpandRequestV1.
    let req = GraphExpandRequestV1::new(
        GraphSeedV1::Explicit { schema_version: 1, logical_ids: vec![IdSpace::logical("n1")] },
        TraversalDirection::Outgoing,
        GraphReadContextV1::Current {
            schema_version: 1,
            context: ReadContextV1 {
                schema_version: 1,
                view: ReadView::default(),
                eligibility: SearchFilter::default(),
            },
        },
        1,
        10,
        100,
    )
    .with_edge_predicates(vec![PropertyPredicate::or(vec![
        PropertyPredicate::in_list(
            "tag",
            vec![PropertyValue::String("x".into()), PropertyValue::String("y".into())],
        ),
        cmp_b,
    ])]);
    let encoded = encode_graph_expand_request_v1(&req).unwrap();
    let decoded = decode_graph_expand_request_v1(&encoded).unwrap();
    assert_eq!(decoded.edge_predicates, req.edge_predicates);

    // Mixed keys in wire JSON must fail closed with nested RFC 6901 field path.
    let encoded_str = std::str::from_utf8(&encoded).unwrap();
    let bad_json = encoded_str.replace(r#""op":"in""#, r#""op":"in","value":"nope""#);
    let err = decode_graph_expand_request_v1(bad_json.as_bytes()).unwrap_err();
    assert_eq!(err.reason, GraphExpansionErrorReasonV1::UnknownField);
    assert!(
        err.field_path.starts_with("/edgePredicates/0/predicates/0"),
        "expected nested RFC 6901 path, got {}",
        err.field_path
    );
}

#[test]
fn f3_real_db_sentinel_collision_differential_and_evidence_clearing() {
    let dir = tempdir().unwrap();
    let engine = open_test_engine(&dir, "f3_sentinel_diff.sqlite");
    engine
        .configure_projections(
            &[
                ProjectionSpec {
                    name: "p".into(),
                    entity_class: PropertyEntityClass::Node,
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    fts: None,
                    vector: None,
                    source: None,
                },
                ProjectionSpec {
                    name: "q".into(),
                    entity_class: PropertyEntityClass::Node,
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    fts: None,
                    vector: None,
                    source: None,
                },
                ProjectionSpec {
                    name: "tag_text".into(),
                    entity_class: PropertyEntityClass::Node,
                    roles: BTreeSet::from([ProjectionRole::Searchable]),
                    fts: Some(ProjectionFts { tokenizer: None }),
                    vector: None,
                    source: None,
                },
            ],
            &[],
        )
        .unwrap();

    let rows_spec: Vec<(&str, &str, Option<PropertyMap>)> = vec![
        (
            "n_empty_str",
            "doc sentinel empty",
            Some(prop_map([
                ("p", PropertyValue::String("".into())),
                ("tag_text", PropertyValue::String("sentinel".into())),
            ])),
        ),
        (
            "n_str_one",
            "doc sentinel str1",
            Some(prop_map([
                ("p", PropertyValue::String("1".into())),
                ("tag_text", PropertyValue::String("sentinel".into())),
            ])),
        ),
        (
            "n_str_x",
            "doc sentinel strx",
            Some(prop_map([
                ("p", PropertyValue::String("x".into())),
                ("tag_text", PropertyValue::String("sentinel".into())),
            ])),
        ),
        (
            "n_int_zero",
            "doc sentinel int0",
            Some(prop_map([
                ("p", PropertyValue::Int(0)),
                ("tag_text", PropertyValue::String("sentinel".into())),
            ])),
        ),
        (
            "n_int_one",
            "doc sentinel int1",
            Some(prop_map([
                ("p", PropertyValue::Int(1)),
                ("tag_text", PropertyValue::String("sentinel".into())),
            ])),
        ),
        (
            "n_int_big",
            "doc sentinel intbig",
            Some(prop_map([
                ("p", PropertyValue::Int((1_i64 << 53) + 1)),
                ("tag_text", PropertyValue::String("sentinel".into())),
            ])),
        ),
        (
            "n_float_neg0",
            "doc sentinel flt0",
            Some(prop_map([
                ("p", PropertyValue::Float(-0.0)),
                ("tag_text", PropertyValue::String("sentinel".into())),
            ])),
        ),
        (
            "n_float_one",
            "doc sentinel flt1",
            Some(prop_map([
                ("p", PropertyValue::Float(1.0)),
                ("tag_text", PropertyValue::String("sentinel".into())),
            ])),
        ),
        (
            "n_bool_t",
            "doc sentinel boolt",
            Some(prop_map([
                ("p", PropertyValue::Bool(true)),
                ("tag_text", PropertyValue::String("sentinel".into())),
            ])),
        ),
        (
            "n_bool_f",
            "doc sentinel boolf",
            Some(prop_map([
                ("p", PropertyValue::Bool(false)),
                ("tag_text", PropertyValue::String("sentinel".into())),
            ])),
        ),
        (
            "n_missing",
            "doc sentinel missing",
            Some(prop_map([("tag_text", PropertyValue::String("sentinel".into()))])),
        ),
    ];

    let writes: Vec<PreparedWrite> = rows_spec
        .iter()
        .map(|(lid, body, props)| make_node("doc", body, lid, props.clone()))
        .collect();
    engine.write(&writes).unwrap();

    // Critical Schema 41 sentinel-collision predicates!
    let cases = vec![
        vec![PropertyPredicate::in_list(
            "p",
            vec![PropertyValue::String("".into()), PropertyValue::String("1".into())],
        )],
        vec![PropertyPredicate::compare(
            "p",
            PropertyComparisonOp::Ne,
            PropertyValue::String("x".into()),
        )],
        vec![PropertyPredicate::in_list(
            "p",
            vec![PropertyValue::Bool(true), PropertyValue::Bool(false)],
        )],
        vec![PropertyPredicate::in_list(
            "p",
            vec![PropertyValue::Int(1), PropertyValue::Int((1_i64 << 53) + 1)],
        )],
        vec![PropertyPredicate::in_list(
            "p",
            vec![PropertyValue::Float(-0.0), PropertyValue::Float(1.0)],
        )],
        vec![PropertyPredicate::or(vec![
            PropertyPredicate::in_list(
                "p",
                vec![PropertyValue::String("".into()), PropertyValue::String("x".into())],
            ),
            PropertyPredicate::compare("p", PropertyComparisonOp::Eq, PropertyValue::Bool(true)),
            PropertyPredicate::compare(
                "p",
                PropertyComparisonOp::Eq,
                PropertyValue::Int((1_i64 << 53) + 1),
            ),
        ])],
    ];

    for preds in cases {
        let expected: BTreeSet<String> = rows_spec
            .iter()
            .filter(|(_, _, props)| {
                preds.iter().all(|pred| eval_reference_oracle(props.as_ref(), pred))
            })
            .map(|(lid, _, _)| (*lid).to_string())
            .collect();

        let filter = make_filter(Some("doc"), preds.clone());

        // 1. search_text_only
        let text_hits = engine
            .search_text_only_filtered("sentinel", Some(filter.clone()), &ReadView::default(), 50)
            .unwrap();
        let text_ids: BTreeSet<String> =
            text_hits.results.iter().map(|h| h.id.value.clone()).collect();
        assert_eq!(text_ids, expected, "search_text_only mismatch for {preds:?}");

        // 2. search_projected_text
        let proj_hits = engine
            .search_projected_text_with_limit(
                "sentinel",
                "tag_text",
                Some(filter.clone()),
                &ReadView::default(),
                50,
                None,
            )
            .unwrap();
        let proj_ids: BTreeSet<String> =
            proj_hits.results.iter().map(|h| h.id.value.clone()).collect();
        assert_eq!(proj_ids, expected, "search_projected_text mismatch for {preds:?}");

        // 3. hybrid search
        let hybrid_hits =
            engine.search_filtered_with_limit("sentinel", Some(filter.clone()), 50).unwrap();
        let hybrid_ids: BTreeSet<String> =
            hybrid_hits.results.iter().map(|h| h.id.value.clone()).collect();
        assert_eq!(hybrid_ids, expected, "hybrid search mismatch for {preds:?}");

        // 4. read.list
        let list_rows = engine
            .read_list_filter("doc", &Filter::try_from(&filter).unwrap(), 50, &ReadView::default())
            .unwrap();
        let list_ids: BTreeSet<String> = list_rows.into_iter().map(|r| r.logical_id).collect();
        assert_eq!(list_ids, expected, "read.list mismatch for {preds:?}");

        // 5. read.canonical_page under 0x50 0x02 frozen context
        let frozen = engine
            .freeze_read_context(&ReadContextV1 {
                schema_version: 1,
                view: ReadView::default(),
                eligibility: filter.clone(),
            })
            .unwrap();
        let page = engine
            .read_canonical_page(
                "doc",
                &frozen,
                &PageRequestV1 { schema_version: 1, limit: 50, cursor: None },
            )
            .unwrap();
        let page_ids: BTreeSet<String> = page.items.into_iter().map(|r| r.logical_id).collect();
        assert_eq!(page_ids, expected, "read.canonical_page mismatch for {preds:?}");

        // 6. collapse (grouped_v1) on small trees
        let collapsed = engine
            .search_text_only_filtered_with_snippets(
                "sentinel",
                Some(filter.clone()),
                &ReadView::default(),
                50,
                None,
                Some(&CollapseOptions::new("p").unwrap().with_max_per_group(50).unwrap()),
            )
            .unwrap();
        let collapse_ids: BTreeSet<String> =
            collapsed.results.iter().map(|h| h.id.value.clone()).collect();
        assert_eq!(collapse_ids, expected, "collapse mismatch for {preds:?}");
    }

    // Oversized F3 tree under collapse (grouped_v1) must fail closed with InvalidArgument.
    let big_in = PropertyPredicate::in_list(
        "p",
        (0..64).map(|i| PropertyValue::String(format!("v{i}_{}", "a".repeat(200)))).collect(),
    );
    let err = engine
        .search_text_only_filtered_with_snippets(
            "sentinel",
            Some(make_filter(Some("doc"), vec![big_in])),
            &ReadView::default(),
            10,
            None,
            Some(&CollapseOptions::new("p").unwrap()),
        )
        .unwrap_err();
    assert!(
        matches!(err, EngineError::InvalidArgument { .. }),
        "expected InvalidArgument, got {err:?}"
    );

    // Ranked + graph evidence clearing with F3 In/Or predicates.
    let src_body = "canonical source text for f3 evidence";
    let src_rev = ArtifactRevisionId::new("rev-src-1").unwrap();
    let src_ver = SourceVersionId::new("ver-src-1").unwrap();
    let src_id = SourceId::new("src:ev1").unwrap();
    let src_hash = CanonicalHash::sha256(sha256_hex(src_body)).unwrap();

    let ev_write_receipt = engine
        .write(&[
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                logical_id: Some("ev_src".into()),
                kind: "source_doc".into(),
                body: src_body.into(),
                source_id: src_id.clone(),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                provenance: WriteProvenanceV1::canonical(src_rev.clone(), src_ver.clone()),
                properties: None,
            }),
            PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                logical_id: Some("ev_art".into()),
                kind: "doc".into(),
                body: "derived f3 evidence artifact".into(),
                source_id: src_id.clone(),
                state: InitialState::Active,
                reason: None,
                valid_from: None,
                valid_until: None,
                provenance: WriteProvenanceV1::derived(
                    ArtifactRevisionId::new("rev-art-1").unwrap(),
                    src_ver.clone(),
                    SourceRevisionId::new("rev-src-1").unwrap(),
                    SourceLocator::whole_body(),
                    src_hash.clone(),
                ),
                properties: Some(prop_map([("p", PropertyValue::String("ev_hit".into()))])),
            }),
            PreparedWrite::ProvenancedEdge(ProvenancedEdgeV1 {
                logical_id: Some("ev_edge".into()),
                kind: "links".into(),
                from: "ev_src".into(),
                to: "ev_art".into(),
                body: Some("source links artifact".into()),
                source_id: src_id,
                confidence: Some(0.95),
                t_valid: None,
                t_invalid: None,
                extractor_model_id: None,
                temporal_fallback: Some(false),
                provenance: WriteProvenanceV1::derived(
                    ArtifactRevisionId::new("rev-edge-1").unwrap(),
                    src_ver,
                    SourceRevisionId::new("rev-src-1").unwrap(),
                    SourceLocator::whole_body(),
                    src_hash,
                ),
                properties: Some(prop_map([("p", PropertyValue::String("edge_ok".into()))])),
            }),
        ])
        .unwrap();

    let ev_filter = make_filter(
        None,
        vec![PropertyPredicate::or(vec![PropertyPredicate::in_list(
            "p",
            vec![PropertyValue::String("ev_hit".into()), PropertyValue::String("other".into())],
        )])],
    );
    let ev_ctx = engine
        .freeze_read_context(&ReadContextV1 {
            schema_version: 1,
            view: ReadView::default(),
            eligibility: ev_filter,
        })
        .unwrap();
    let mut ev_req =
        EvidenceSearchRequestV1::new("derived f3 evidence artifact".into(), ev_ctx.clone());
    ev_req.limit = 10;
    let ev_res = engine.search_with_evidence(&ev_req).unwrap();
    assert_eq!(ev_res.evidence.len(), 1);
    let resolved = engine
        .resolve_evidence(&EvidenceResolveRequestV1 {
            schema_version: 1,
            context: ev_ctx,
            evidence_ref: ev_res.evidence[0].evidence_ref.clone(),
        })
        .unwrap();
    assert_eq!(resolved.canonical_source_body, src_body);

    // Graph expand with F3 edge_predicates + target_predicates + fdbgev1. tag-4 exact 704-char token.
    let g_ctx = engine
        .freeze_read_context(&ReadContextV1 {
            schema_version: 1,
            view: ReadView::default(),
            eligibility: SearchFilter::default(),
        })
        .unwrap();
    let g_req = GraphExpandRequestV1::new(
        GraphSeedV1::Explicit { schema_version: 1, logical_ids: vec![IdSpace::logical("ev_src")] },
        TraversalDirection::Outgoing,
        GraphReadContextV1::Frozen { schema_version: 1, context: g_ctx.clone() },
        1,
        10,
        100,
    )
    .with_edge_kinds(vec!["links".into()])
    .with_target_kinds(vec!["doc".into()])
    .with_edge_predicates(vec![PropertyPredicate::in_list(
        "p",
        vec![PropertyValue::String("edge_ok".into()), PropertyValue::String("alt".into())],
    )])
    .with_target_predicates(vec![PropertyPredicate::or(vec![PropertyPredicate::in_list(
        "p",
        vec![PropertyValue::String("ev_hit".into())],
    )])])
    .with_evidence(true);
    let g_res = engine.graph_expand(&g_req).unwrap();
    assert_eq!(g_res.targets.len(), 1);
    assert_eq!(g_res.targets[0].logical_id, "ev_art");
    let sidecar = g_res.evidence.expect("graph evidence sidecar");
    assert_eq!(sidecar.entries.len(), 1);
    let gref = &sidecar.entries[0].target_evidence_ref;
    assert_eq!(gref.as_str().len(), 704);
    assert!(gref.as_str().starts_with("fdbgev1."));
    let g_resolved = engine
        .resolve_graph_evidence(&GraphEvidenceResolveRequestV1 {
            schema_version: 1,
            context: g_ctx.clone(),
            evidence_ref: gref.clone(),
        })
        .unwrap();
    assert_eq!(g_resolved.canonical_source_body, src_body);

    // Tampered fdbgev1. token fails closed.
    let mut tampered_str = gref.as_str().to_string();
    let last_char = tampered_str.pop().unwrap();
    tampered_str.push(if last_char == '0' { '1' } else { '0' });
    let tampered = fathomdb_engine::GraphEvidenceRefV1::new(tampered_str).unwrap();
    let tamper_err = engine
        .resolve_graph_evidence(&GraphEvidenceResolveRequestV1 {
            schema_version: 1,
            context: g_ctx.clone(),
            evidence_ref: tampered,
        })
        .unwrap_err();
    assert!(matches!(tamper_err, EngineError::Evidence(_)), "got {tamper_err:?}");

    // Historical graph_expand with as_of_write_cursor + F3 predicates.
    let hist_req =
        g_req.clone().with_evidence(false).with_as_of_write_cursor(ev_write_receipt.cursor);
    let hist_res = engine.graph_expand(&hist_req).unwrap();
    assert_eq!(hist_res.targets.len(), 1);
    assert_eq!(hist_res.targets[0].logical_id, "ev_art");
}

#[test]
fn read_catalog_non_blocking_under_concurrent_writer_and_zero_writes() {
    let _hook_read = CATALOG_HOOK_LOCK.read().unwrap();
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("catalog_concurrent_writer.sqlite");
    let engine = Engine::open(&db_path).unwrap().engine;
    engine.write(&[make_node("doc", "hello world", "d1", None)]).unwrap();

    // Acquire a concurrent SQLite BEGIN IMMEDIATE transaction on a separate connection
    // to prove read_catalog uses a DEFERRED reader transaction and does not block on writers
    // or mutate database state (data_version / write_cursor).
    let writer_conn = rusqlite::Connection::open(&db_path).unwrap();
    writer_conn.execute_batch("BEGIN IMMEDIATE;").unwrap();
    let cursor_before = engine.read_visibility_state().unwrap().canonical_write_boundary;
    let started = std::time::Instant::now();
    let cat = engine.read_catalog().expect("read_catalog must not block on BEGIN IMMEDIATE writer");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(2),
        "read_catalog blocked unexpectedly: {:?}",
        started.elapsed()
    );
    assert_eq!(cat.namespace_counts.nodes, 1);
    writer_conn.execute_batch("ROLLBACK;").unwrap();
    assert_eq!(engine.read_visibility_state().unwrap().canonical_write_boundary, cursor_before);
}

#[cfg(feature = "test-hooks")]
#[test]
fn canonical_page_multi_value_in_uses_secondary_cpv_index() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("cpv_in_plan.sqlite");
    let engine = Engine::open(&db_path).unwrap().engine;
    configure_node_filterable(&engine, &["p", "n", "b"]);
    let writes: Vec<PreparedWrite> = (0..50)
        .map(|i| {
            make_node(
                "doc",
                &format!("body {i}"),
                &format!("lid_{i}"),
                Some(prop_map([
                    ("p", PropertyValue::String(format!("v{}", i % 10))),
                    ("n", PropertyValue::Int(i % 10)),
                    ("b", PropertyValue::Bool(i % 2 == 0)),
                ])),
            )
        })
        .collect();
    engine.write(&writes).unwrap();

    // Explain the ACTUAL SQL + binds generated by `read::canonical_page_query`
    // (`driver_is_eq = false` -> `+cpv_0.write_cursor > ?after_idx`, `ORDER BY n.write_cursor ASC`).
    let cases = [
        (
            "canonical_property_values_text_idx",
            PropertyPredicate::in_list(
                "p",
                vec![PropertyValue::String("v1".into()), PropertyValue::String("v2".into())],
            ),
        ),
        (
            "canonical_property_values_num_idx",
            PropertyPredicate::in_list("n", vec![PropertyValue::Int(1), PropertyValue::Int(2)]),
        ),
        (
            "canonical_property_values_bool_idx",
            PropertyPredicate::in_list(
                "b",
                vec![PropertyValue::Bool(true), PropertyValue::Bool(false)],
            ),
        ),
    ];
    for (expected_idx, pred) in cases {
        let filter = make_filter(Some("doc"), vec![pred]);
        let plan = engine
            .explain_canonical_page_query_for_test("doc", &filter)
            .expect("explain live canonical_page_query");
        let joined = plan.join("\n");
        assert!(
            joined.contains(expected_idx),
            "expected {expected_idx} in EXPLAIN QUERY PLAN, got:\n{joined}"
        );
        assert!(
            !joined.contains("SCAN cpv_0"),
            "must not full-scan clustered PK of cpv_0, got:\n{joined}"
        );
    }
}

#[cfg(feature = "test-hooks")]
#[test]
fn s40_real_db_path_a_vector_arm_pushdown_and_cpv_preselection_sentinel_oracle() {
    use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
    use fathomdb_engine::{ProjectionFts, ProjectionVector, TestEmbedderChoice};
    use std::sync::Arc;

    #[derive(Debug)]
    struct ConstantUnitEmbedder;
    impl Embedder for ConstantUnitEmbedder {
        fn identity(&self) -> EmbedderIdentity {
            EmbedderIdentity::new("s40-const-unit", "v1", 4)
        }
        fn embed(&self, _text: &str) -> Result<Vector, EmbedderError> {
            Ok(vec![1.0, 0.0, 0.0, 0.0])
        }
    }

    let dir = tempdir().unwrap();
    let db_path = dir.path().join("s40_path_a_vector.sqlite");
    let engine = Engine::open_with_test_choice_and_config_for_test(
        &db_path,
        TestEmbedderChoice::Caller(Arc::new(ConstantUnitEmbedder)),
        EngineConfig::default(),
    )
    .expect("open vector engine")
    .engine;

    // Configure filterable properties AND a vector projection on kind "doc" so Path A
    // populates `_fathomdb_vector_chunk_attrs` with typed property attributes.
    engine
        .configure_projections(
            &[
                ProjectionSpec {
                    name: "v".into(),
                    entity_class: PropertyEntityClass::Node,
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    fts: None,
                    vector: None,
                    source: None,
                },
                ProjectionSpec {
                    name: "tag".into(),
                    entity_class: PropertyEntityClass::Node,
                    roles: BTreeSet::from([ProjectionRole::Filterable]),
                    fts: None,
                    vector: None,
                    source: None,
                },
                ProjectionSpec {
                    name: "vec_doc".into(),
                    entity_class: PropertyEntityClass::Node,
                    roles: BTreeSet::from([ProjectionRole::Searchable]),
                    fts: Some(ProjectionFts { tokenizer: None }),
                    vector: Some(ProjectionVector {
                        embedder: None,
                        dense_readiness: None,
                        kinds: Some(vec!["doc".into()]),
                    }),
                    source: None,
                },
            ],
            &[],
        )
        .expect("configure vector + filterable projections");

    // Seed Schema 41 sentinel-collision rows with bodies that do NOT match our query token
    // `"zzvectoronlyprobe"` so ONLY `execute_vector_arm` contributes hits!
    let rows: Vec<(&str, Option<PropertyMap>)> = vec![
        (
            "s_empty",
            Some(prop_map([
                ("v", PropertyValue::String("".into())),
                ("tag", PropertyValue::Bool(true)),
            ])),
        ),
        (
            "s_one",
            Some(prop_map([
                ("v", PropertyValue::String("1".into())),
                ("tag", PropertyValue::Bool(false)),
            ])),
        ),
        (
            "i_one",
            Some(prop_map([("v", PropertyValue::Int(1)), ("tag", PropertyValue::Bool(true))])),
        ),
        (
            "f_one",
            Some(prop_map([("v", PropertyValue::Float(1.5)), ("tag", PropertyValue::Bool(false))])),
        ),
        (
            "b_true",
            Some(prop_map([
                ("v", PropertyValue::Bool(true)),
                ("tag", PropertyValue::String("x".into())),
            ])),
        ),
        (
            "b_false",
            Some(prop_map([
                ("v", PropertyValue::Bool(false)),
                ("tag", PropertyValue::String("y".into())),
            ])),
        ),
        ("missing", None),
    ];
    let writes: Vec<PreparedWrite> = rows
        .iter()
        .map(|(lid, props)| {
            make_node("doc", &format!("unrelated document alpha {lid}"), lid, props.clone())
        })
        .collect();
    engine.write(&writes).expect("write vector rows");
    engine.drain(10_000).expect("drain vector backlog");

    // Prove `_fathomdb_vector_chunk_attrs` is genuinely populated on disk (Path A active!).
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let chunk_count: i64 =
        conn.query_row("SELECT count(*) FROM _fathomdb_vector_chunks", [], |r| r.get(0)).unwrap();
    let attr_count: i64 = conn
        .query_row("SELECT count(*) FROM _fathomdb_vector_chunk_attrs", [], |r| r.get(0))
        .unwrap();
    assert!(chunk_count > 0, "expected Path A packed vector chunks to be populated");
    assert!(attr_count > 0, "expected _fathomdb_vector_chunk_attrs to be populated");

    let cases: Vec<Vec<PropertyPredicate>> = vec![
        // Path A packed-attr pushdown: String In ["", "1"] (MUST exclude Int/Float/missing "" sentinel!)
        vec![PropertyPredicate::in_list(
            "v",
            vec![PropertyValue::String("".into()), PropertyValue::String("1".into())],
        )],
        // Path A packed-attr pushdown: String Ne "x" (MUST exclude Int/Float/Bool/missing!)
        vec![PropertyPredicate::compare(
            "v",
            PropertyComparisonOp::Ne,
            PropertyValue::String("x".into()),
        )],
        // Path A packed-attr pushdown: Bool In [true, false] (MUST match ONLY Bool!)
        vec![PropertyPredicate::in_list(
            "v",
            vec![PropertyValue::Bool(true), PropertyValue::Bool(false)],
        )],
        // Path A packed-attr pushdown: conjunction across two keys + contradiction
        vec![
            PropertyPredicate::in_list(
                "v",
                vec![PropertyValue::String("".into()), PropertyValue::String("1".into())],
            ),
            PropertyPredicate::compare("tag", PropertyComparisonOp::Eq, PropertyValue::Bool(true)),
        ],
        vec![
            PropertyPredicate::in_list(
                "v",
                vec![PropertyValue::String("".into()), PropertyValue::String("1".into())],
            ),
            PropertyPredicate::in_list("v", vec![PropertyValue::Bool(true)]),
        ],
        // SQLite CPV preselection fallback: Int In, Float In, Or, mixed numeric + string
        vec![PropertyPredicate::in_list("v", vec![PropertyValue::Int(1), PropertyValue::Int(2)])],
        vec![PropertyPredicate::in_list(
            "v",
            vec![PropertyValue::Float(1.5), PropertyValue::Float(2.5)],
        )],
        vec![PropertyPredicate::or(vec![
            PropertyPredicate::in_list(
                "v",
                vec![PropertyValue::String("".into()), PropertyValue::String("1".into())],
            ),
            PropertyPredicate::compare("v", PropertyComparisonOp::Eq, PropertyValue::Int(1)),
        ])],
    ];

    for preds in cases {
        let expected: BTreeSet<String> = rows
            .iter()
            .filter(|(_, props)| preds.iter().all(|p| eval_reference_oracle(props.as_ref(), p)))
            .map(|(lid, _)| (*lid).to_string())
            .collect();
        let filter = make_filter(Some("doc"), preds.clone());
        let res = engine
            .search_filtered("zzvectoronlyprobe", Some(filter))
            .expect("hybrid vector search");
        assert!(
            res.results.iter().all(|h| h.branch == fathomdb_engine::SoftFallbackBranch::Vector),
            "all hits must originate from Path A vector arm for query zzzvectoronlyprobe; preds={preds:?}"
        );
        let got: BTreeSet<String> = res.results.into_iter().map(|h| h.id.value).collect();
        assert_eq!(got, expected, "vector arm mismatch for preds={preds:?}");
    }
    engine.close().unwrap();
}

fn arb_scalar() -> impl Strategy<Value = PropertyValue> {
    prop_oneof![
        prop_oneof![
            Just("".to_string()),
            Just("1".to_string()),
            Just("x".to_string()),
            Just("a".to_string()),
        ]
        .prop_map(PropertyValue::String),
        prop_oneof![Just(0_i64), Just(1_i64), Just(-1_i64), Just(42_i64), Just((1_i64 << 53) + 1),]
            .prop_map(PropertyValue::Int),
        prop_oneof![Just(-0.0_f64), Just(0.0_f64), Just(1.0_f64), Just(5.5_f64)]
            .prop_map(PropertyValue::Float),
        any::<bool>().prop_map(PropertyValue::Bool),
    ]
}

fn arb_leaf() -> impl Strategy<Value = PropertyPredicate> {
    let key = prop_oneof![Just("p".to_string()), Just("q".to_string())];
    let compare = (
        key.clone(),
        prop_oneof![
            Just(PropertyComparisonOp::Eq),
            Just(PropertyComparisonOp::Ne),
            Just(PropertyComparisonOp::Lt),
            Just(PropertyComparisonOp::Lte),
            Just(PropertyComparisonOp::Gt),
            Just(PropertyComparisonOp::Gte),
        ],
        arb_scalar(),
    )
        .prop_filter("no bool ordering", |(_, op, val)| {
            !matches!(
                (op, val),
                (
                    PropertyComparisonOp::Lt
                        | PropertyComparisonOp::Lte
                        | PropertyComparisonOp::Gt
                        | PropertyComparisonOp::Gte,
                    PropertyValue::Bool(_)
                )
            )
        })
        .prop_map(|(k, op, v)| PropertyPredicate::compare(k, op, v));

    let in_str = (
        key.clone(),
        proptest::collection::vec(
            prop_oneof![
                Just("".to_string()),
                Just("1".to_string()),
                Just("x".to_string()),
                Just("a".to_string()),
            ]
            .prop_map(PropertyValue::String),
            1..=4,
        ),
    )
        .prop_map(|(k, vs)| PropertyPredicate::in_list(k, vs));

    let in_int = (
        key.clone(),
        proptest::collection::vec(
            prop_oneof![
                Just(0_i64),
                Just(1_i64),
                Just(-1_i64),
                Just(42_i64),
                Just((1_i64 << 53) + 1),
            ]
            .prop_map(PropertyValue::Int),
            1..=4,
        ),
    )
        .prop_map(|(k, vs)| PropertyPredicate::in_list(k, vs));

    let in_float = (
        key.clone(),
        proptest::collection::vec(
            prop_oneof![Just(-0.0_f64), Just(0.0_f64), Just(1.0_f64), Just(5.5_f64)]
                .prop_map(PropertyValue::Float),
            1..=4,
        ),
    )
        .prop_map(|(k, vs)| PropertyPredicate::in_list(k, vs));

    let in_bool =
        (key, proptest::collection::vec(any::<bool>().prop_map(PropertyValue::Bool), 1..=3))
            .prop_map(|(k, vs)| PropertyPredicate::in_list(k, vs));

    prop_oneof![compare, in_str, in_int, in_float, in_bool]
}

fn arb_f3_tree() -> impl Strategy<Value = Vec<PropertyPredicate>> {
    let depth2 = prop_oneof![
        arb_leaf(),
        proptest::collection::vec(arb_leaf(), 1..=3).prop_map(PropertyPredicate::and),
        proptest::collection::vec(arb_leaf(), 1..=3).prop_map(PropertyPredicate::or),
    ];
    let depth1 = prop_oneof![
        arb_leaf(),
        proptest::collection::vec(depth2.clone(), 1..=3).prop_map(PropertyPredicate::and),
        proptest::collection::vec(depth2, 1..=3).prop_map(PropertyPredicate::or),
    ];
    proptest::collection::vec(depth1, 1..=3)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    #[test]
    fn proptest_f3_differential_sql_oracle(preds in arb_f3_tree()) {
        let dir = tempdir().unwrap();

        // Seed a foreign-scope row first so multi-scope isolation is exercised on every run.
        {
            let other =
                open_scoped_engine(&dir, "prop_oracle.sqlite", ScopePolicy::single("tenant_other"));
            other
                .write(&[make_node(
                    "doc",
                    "common token foreign",
                    "r_foreign",
                    Some(prop_map([
                        ("p", PropertyValue::String("".into())),
                        ("q", PropertyValue::Int(0)),
                        ("title", PropertyValue::String("projcommon foreign".into())),
                        ("grp", PropertyValue::String("g_foreign".into())),
                    ])),
                )])
                .unwrap();
            other.close().unwrap();
        }

        let engine =
            open_scoped_engine(&dir, "prop_oracle.sqlite", ScopePolicy::single("tenant_a"));

        engine
            .configure_projections(
                &[
                    ProjectionSpec {
                        name: "p".into(),
                        entity_class: PropertyEntityClass::Node,
                        roles: BTreeSet::from([ProjectionRole::Filterable]),
                        fts: None,
                        vector: None,
                        source: None,
                    },
                    ProjectionSpec {
                        name: "q".into(),
                        entity_class: PropertyEntityClass::Node,
                        roles: BTreeSet::from([ProjectionRole::Filterable]),
                        fts: None,
                        vector: None,
                        source: None,
                    },
                    ProjectionSpec {
                        name: "grp".into(),
                        entity_class: PropertyEntityClass::Node,
                        roles: BTreeSet::from([ProjectionRole::Filterable]),
                        fts: None,
                        vector: None,
                        source: None,
                    },
                    ProjectionSpec {
                        name: "title".into(),
                        entity_class: PropertyEntityClass::Node,
                        roles: BTreeSet::from([ProjectionRole::Searchable]),
                        fts: Some(fathomdb_engine::ProjectionFts { tokenizer: None }),
                        vector: None,
                        source: None,
                    },
                ],
                &[],
            )
            .unwrap();

        let rows: Vec<(&str, Option<PropertyMap>)> = vec![
            ("r0", Some(prop_map([("p", PropertyValue::String("".into())), ("q", PropertyValue::Int(0)), ("title", PropertyValue::String("projcommon r0".into())), ("grp", PropertyValue::String("g0".into()))]))),
            ("r1", Some(prop_map([("p", PropertyValue::String("1".into())), ("q", PropertyValue::Float(-0.0)), ("title", PropertyValue::String("projcommon r1".into())), ("grp", PropertyValue::String("g1".into()))]))),
            ("r2", Some(prop_map([("p", PropertyValue::Int(1)), ("q", PropertyValue::Bool(true)), ("title", PropertyValue::String("projcommon r2".into())), ("grp", PropertyValue::String("g2".into()))]))),
            ("r3", Some(prop_map([("p", PropertyValue::Float(1.0)), ("q", PropertyValue::Bool(false)), ("title", PropertyValue::String("projcommon r3".into())), ("grp", PropertyValue::String("g3".into()))]))),
            ("r4", Some(prop_map([("p", PropertyValue::Int((1_i64 << 53) + 1)), ("q", PropertyValue::String("x".into())), ("title", PropertyValue::String("projcommon r4".into())), ("grp", PropertyValue::String("g4".into()))]))),
            ("r5", Some(prop_map([("p", PropertyValue::Bool(true)), ("q", PropertyValue::Float(5.5)), ("title", PropertyValue::String("projcommon r5".into())), ("grp", PropertyValue::String("g5".into()))]))),
            ("r6", Some(prop_map([("title", PropertyValue::String("projcommon r6".into())), ("grp", PropertyValue::String("g6".into()))]))),
        ];

        // Write an older version of r0 first so it becomes superseded when active rows write.
        engine
            .write(&[make_node(
                "doc",
                "common token r0 old",
                "r0",
                Some(prop_map([
                    ("p", PropertyValue::String("x".into())),
                    ("q", PropertyValue::Int(42)),
                    ("title", PropertyValue::String("projcommon r0 old".into())),
                    ("grp", PropertyValue::String("g0".into())),
                ])),
            )])
            .unwrap();

        let mut writes: Vec<PreparedWrite> = vec![make_node("seed", "root seed", "seed_root", None)];
        for (lid, props) in &rows {
            writes.push(make_node("doc", &format!("common token {lid}"), lid, props.clone()));
            writes.push(make_edge("rel", "seed_root", lid, "edge", &format!("e_{lid}"), None));
        }
        // Inactive (pending) and out-of-window rows that must NEVER surface under ReadView::default().
        writes.push(PreparedWrite::Node {
            kind: "doc".into(),
            body: "common token inactive".into(),
            logical_id: Some("r_inactive".into()),
            source_id: SourceId::new("src:r_inactive").unwrap(),
            state: InitialState::Pending,
            reason: None,
            valid_from: None,
            valid_until: None,
            properties: Some(prop_map([
                ("p", PropertyValue::String("".into())),
                ("q", PropertyValue::Int(0)),
                ("title", PropertyValue::String("projcommon inactive".into())),
                ("grp", PropertyValue::String("g_inact".into())),
            ])),
        });
        writes.push(PreparedWrite::Node {
            kind: "doc".into(),
            body: "common token expired".into(),
            logical_id: Some("r_expired".into()),
            source_id: SourceId::new("src:r_expired").unwrap(),
            state: InitialState::Active,
            reason: None,
            valid_from: Some(1),
            valid_until: Some(2),
            properties: Some(prop_map([
                ("p", PropertyValue::String("".into())),
                ("q", PropertyValue::Int(0)),
                ("title", PropertyValue::String("projcommon expired".into())),
                ("grp", PropertyValue::String("g_exp".into())),
            ])),
        });
        engine.write(&writes).unwrap();

        let expected: BTreeSet<String> = rows
            .iter()
            .filter(|(_, props)| preds.iter().all(|p| eval_reference_oracle(props.as_ref(), p)))
            .map(|(lid, _)| (*lid).to_string())
            .collect();

        let filter = make_filter(Some("doc"), preds.clone());

        // 1. search_text_only_filtered
        let text_ids: BTreeSet<String> = engine
            .search_text_only_filtered("common", Some(filter.clone()), &ReadView::default(), 50)
            .unwrap()
            .results
            .into_iter()
            .map(|h| h.id.value)
            .collect();
        prop_assert_eq!(&text_ids, &expected);

        // 2. search_projected_text
        let proj_ids: BTreeSet<String> = engine
            .search_projected_text("projcommon", "title", Some(filter.clone()), &ReadView::default())
            .unwrap()
            .results
            .into_iter()
            .map(|h| h.id.value)
            .collect();
        prop_assert_eq!(&proj_ids, &expected);

        // 3. read_list_filter
        let list_ids: BTreeSet<String> = engine
            .read_list_filter("doc", &Filter::try_from(&filter).unwrap(), 50, &ReadView::default())
            .unwrap()
            .into_iter()
            .map(|r| r.logical_id)
            .collect();
        prop_assert_eq!(&list_ids, &expected);

        // 4. read_canonical_page (0x50 0x02 frozen context)
        let frozen = engine
            .freeze_read_context(&ReadContextV1 {
                schema_version: 1,
                view: ReadView::default(),
                eligibility: filter.clone(),
            })
            .unwrap();
        let page_ids: BTreeSet<String> = engine
            .read_canonical_page(
                "doc",
                &frozen,
                &PageRequestV1 { schema_version: 1, limit: 50, cursor: None },
            )
            .unwrap()
            .items
            .into_iter()
            .map(|r| r.logical_id)
            .collect();
        prop_assert_eq!(&page_ids, &expected);

        // 5. graph_expand (target_predicates)
        let mut g_req = GraphExpandRequestV1::new(
            GraphSeedV1::Explicit {
                schema_version: 1,
                logical_ids: vec![IdSpace::logical("seed_root")],
            },
            TraversalDirection::Outgoing,
            GraphReadContextV1::Current {
                schema_version: 1,
                context: ReadContextV1 {
                    schema_version: 1,
                    view: ReadView::default(),
                    eligibility: SearchFilter::default(),
                },
            },
            1,
            50,
            200,
        )
        .with_target_predicates(preds);
        g_req.edge_kinds = vec!["rel".into()];
        g_req.target_kinds = vec!["doc".into()];
        let graph_ids: BTreeSet<String> = engine
            .graph_expand(&g_req)
            .unwrap()
            .targets
            .into_iter()
            .map(|t| t.logical_id)
            .collect();
        prop_assert_eq!(&graph_ids, &expected);

        // 6. collapse (grouped_v1 search with unique grp per row; trees exceeding grouped_v1's
        // fixed 49,152 B working-byte ceiling fail closed with InvalidArgument per ADR #111).
        let collapse_opts = fathomdb_engine::CollapseOptions::new("grp").unwrap();
        match engine.search_reranked_view_with_ce_options(
            "common",
            Some(filter),
            0,
            false,
            0.3,
            0,
            false,
            &ReadView::default(),
            50,
            None,
            &fathomdb_engine::GraphArmOptions::default(),
            false,
            &fathomdb_engine::CeSearchOptions::default(),
            Some(&collapse_opts),
        ) {
            Ok(res) => {
                let collapse_ids: BTreeSet<String> =
                    res.results.into_iter().map(|h| h.id.value).collect();
                prop_assert_eq!(&collapse_ids, &expected);
            }
            Err(EngineError::InvalidArgument { msg })
                if msg.contains("bounded grouping input or resource envelope exceeded") => {}
            Err(other) => prop_assert!(false, "unexpected collapse error: {other:?}"),
        }
    }
}
