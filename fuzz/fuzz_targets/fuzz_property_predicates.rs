#![no_main]

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, OnceLock};

use arbitrary::Unstructured;
use fathomdb_embedder_api::{Embedder, EmbedderError, EmbedderIdentity, Vector};
use fathomdb_engine::{
    encode_resolved_graph_evidence_v1, ActivateStagedSourceV1, ActuationBatchV1,
    ActuationOperationV1, ArtifactRevisionId, CanonicalHash, DenseReadiness, EmbedderChoice,
    Engine, EngineConfig, EvidenceArtifactLifecycleV1, Filter, FilterTerm, GraphEvidenceArtifactV1,
    InitialState, LifecycleState, PreparedWrite, ProjectionFts, ProjectionRole, ProjectionSpec,
    ProjectionTarget, ProjectionVector, PropertyComparisonOp, PropertyEntityClass, PropertyMap,
    PropertyPredicate, PropertyValue, ProvenancedNodeV1, ReadContextV1, ReadView,
    ResolvedGraphEvidenceV1, SearchFilter, SourceDependencyRegistrationV1, SourceId, SourceLocator,
    SourceRevisionId, SourceVersionId, TestEmbedderChoice, VectorRetentionMode, WriteProvenanceV1,
};
use libfuzzer_sys::fuzz_target;
use sha2::{Digest, Sha256};
use tempfile::TempDir;

struct FuzzMockEmbedder;

impl Embedder for FuzzMockEmbedder {
    fn identity(&self) -> EmbedderIdentity {
        EmbedderIdentity::new("fuzz-prop-emb", "v1", 4)
    }

    fn embed(&self, text: &str) -> Result<Vector, EmbedderError> {
        let mut h = 0x811c_9dc5_u32;
        for b in text.as_bytes() {
            h ^= u32::from(*b);
            h = h.wrapping_mul(0x0100_0193);
        }
        let mut v = [
            ((h & 0xff) as f32) + 1.0,
            (((h >> 8) & 0xff) as f32) + 1.0,
            (((h >> 16) & 0xff) as f32) + 1.0,
            (((h >> 24) & 0xff) as f32) + 1.0,
        ];
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        for x in &mut v {
            *x /= norm;
        }
        Ok(v.to_vec())
    }
}

struct PropertyFixture {
    _dir: TempDir,
    engine: Engine,
    writes: u64,
}

struct ActiveOnlyPropertyFixture {
    _dir: TempDir,
    engine: Engine,
    writes: u64,
    seq: u64,
    active_parent: Option<(String, String)>,
}

fn active_only_fixture() -> &'static Mutex<ActiveOnlyPropertyFixture> {
    static FIXTURE: OnceLock<Mutex<ActiveOnlyPropertyFixture>> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        let dir = TempDir::new().expect("tempdir for fuzz_property_predicates active_only");
        let path = dir.path().join("props_active_only_fuzz.sqlite");
        let cfg = EngineConfig::default().with_vector_retention(VectorRetentionMode::ActiveOnly);
        let engine = Engine::open_with_test_choice_and_config_for_test(
            &path,
            TestEmbedderChoice::Caller(Arc::new(FuzzMockEmbedder)),
            cfg,
        )
        .expect("open active_only property fixture engine")
        .engine;
        engine
            .configure_projections(
                &[
                    ProjectionSpec {
                        name: "p_int".to_string(),
                        roles: BTreeSet::from([ProjectionRole::Filterable]),
                        fts: None,
                        vector: None,
                        source: None,
                        entity_class: PropertyEntityClass::Node,
                    },
                    ProjectionSpec {
                        name: "p_flt".to_string(),
                        roles: BTreeSet::from([ProjectionRole::Filterable]),
                        fts: None,
                        vector: None,
                        source: None,
                        entity_class: PropertyEntityClass::Node,
                    },
                    ProjectionSpec {
                        name: "p_str".to_string(),
                        roles: BTreeSet::from([ProjectionRole::Filterable]),
                        fts: None,
                        vector: None,
                        source: None,
                        entity_class: PropertyEntityClass::Node,
                    },
                    ProjectionSpec {
                        name: "p_bool".to_string(),
                        roles: BTreeSet::from([ProjectionRole::Filterable]),
                        fts: None,
                        vector: None,
                        source: None,
                        entity_class: PropertyEntityClass::Node,
                    },
                    ProjectionSpec {
                        name: "parent_id".to_string(),
                        roles: BTreeSet::from([ProjectionRole::Filterable]),
                        fts: None,
                        vector: None,
                        source: None,
                        entity_class: PropertyEntityClass::Node,
                    },
                    ProjectionSpec {
                        name: "memory".to_string(),
                        roles: BTreeSet::from([ProjectionRole::Searchable]),
                        fts: Some(ProjectionFts { tokenizer: None }),
                        vector: Some(ProjectionVector {
                            embedder: None,
                            dense_readiness: None,
                            kinds: Some(vec![
                                "note".to_string(),
                                "parent_doc".to_string(),
                                "chunk".to_string(),
                            ]),
                        }),
                        source: None,
                        entity_class: PropertyEntityClass::Node,
                    },
                ],
                &[],
            )
            .expect("configure active_only property fixture projections");
        Mutex::new(ActiveOnlyPropertyFixture {
            _dir: dir,
            engine,
            writes: 0,
            seq: 0,
            active_parent: None,
        })
    })
}

fn fixture() -> &'static Mutex<PropertyFixture> {
    static FIXTURE: OnceLock<Mutex<PropertyFixture>> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        let dir = TempDir::new().expect("tempdir for fuzz_property_predicates");
        let path = dir.path().join("props_fuzz.sqlite");
        let engine = Engine::open_with_choice(&path, EmbedderChoice::None)
            .expect("open property fixture engine")
            .engine;
        engine
            .configure_projections(
                &[
                    ProjectionSpec {
                        name: "p_int".to_string(),
                        roles: BTreeSet::from([ProjectionRole::Filterable]),
                        fts: None,
                        vector: None,
                        source: None,
                        entity_class: PropertyEntityClass::Node,
                    },
                    ProjectionSpec {
                        name: "p_flt".to_string(),
                        roles: BTreeSet::from([ProjectionRole::Filterable]),
                        fts: None,
                        vector: None,
                        source: None,
                        entity_class: PropertyEntityClass::Node,
                    },
                    ProjectionSpec {
                        name: "p_str".to_string(),
                        roles: BTreeSet::from([ProjectionRole::Filterable]),
                        fts: None,
                        vector: None,
                        source: None,
                        entity_class: PropertyEntityClass::Node,
                    },
                    ProjectionSpec {
                        name: "p_bool".to_string(),
                        roles: BTreeSet::from([ProjectionRole::Filterable]),
                        fts: None,
                        vector: None,
                        source: None,
                        entity_class: PropertyEntityClass::Node,
                    },
                ],
                &[],
            )
            .expect("configure property fixture projections");
        Mutex::new(PropertyFixture { _dir: dir, engine, writes: 0 })
    })
}

fn arb_str(u: &mut Unstructured<'_>, max_len: usize) -> String {
    match u.int_in_range(0..=8).unwrap_or(0) {
        0 => String::new(),
        1 => "a\0b".to_string(),
        2 => "a\x1eb".to_string(),
        3 => "p_int".to_string(),
        4 => "p_flt".to_string(),
        5 => "p_str".to_string(),
        6 => "p_bool".to_string(),
        _ => {
            let s: String = u.arbitrary().unwrap_or_default();
            s.chars().take(max_len).collect()
        }
    }
}

fn arb_i64_edge(u: &mut Unstructured<'_>) -> i64 {
    match u.int_in_range(0..=11).unwrap_or(0) {
        0 => i64::MIN,
        1 => i64::MAX,
        2 => 0,
        3 => -1,
        4 => 1,
        5 => (1_i64 << 53) - 1,
        6 => 1_i64 << 53,
        7 => (1_i64 << 53) + 1,
        8 => -(1_i64 << 53) - 1,
        9 => -(1_i64 << 53),
        10 => i64::MIN + 1,
        _ => u.arbitrary().unwrap_or(0),
    }
}

fn arb_f64_edge(u: &mut Unstructured<'_>) -> f64 {
    match u.int_in_range(0..=14).unwrap_or(0) {
        0 => f64::NAN,
        1 => f64::INFINITY,
        2 => f64::NEG_INFINITY,
        3 => -0.0,
        4 => 0.0,
        5 => f64::MIN_POSITIVE,
        6 => -f64::MIN_POSITIVE,
        7 => f64::MAX,
        8 => f64::MIN,
        9 => 9_223_372_036_854_775_808.0,
        10 => -9_223_372_036_854_775_808.0,
        11 => f64::from_bits(1),
        12 => f64::from_bits(0x8000_0000_0000_0001),
        13 => (1_i64 << 53) as f64,
        _ => f64::from_bits(u.arbitrary().unwrap_or(0)),
    }
}

fn arb_prop_value(u: &mut Unstructured<'_>) -> PropertyValue {
    match u.int_in_range(0..=3).unwrap_or(0) {
        0 => PropertyValue::String(arb_str(u, 64)),
        1 => PropertyValue::Int(arb_i64_edge(u)),
        2 => PropertyValue::Float(arb_f64_edge(u)),
        _ => PropertyValue::Bool(u.arbitrary().unwrap_or(false)),
    }
}

fn arb_op(u: &mut Unstructured<'_>) -> PropertyComparisonOp {
    match u.int_in_range(0..=5).unwrap_or(0) {
        0 => PropertyComparisonOp::Eq,
        1 => PropertyComparisonOp::Ne,
        2 => PropertyComparisonOp::Lt,
        3 => PropertyComparisonOp::Lte,
        4 => PropertyComparisonOp::Gt,
        _ => PropertyComparisonOp::Gte,
    }
}

fn arb_f3_predicate(u: &mut Unstructured<'_>, depth: usize) -> PropertyPredicate {
    let tag = if depth >= 4 {
        u.int_in_range(0..=1).unwrap_or(0)
    } else {
        u.int_in_range(0..=3).unwrap_or(0)
    };
    match tag {
        0 => PropertyPredicate::Compare {
            key: arb_str(u, 32),
            op: arb_op(u),
            value: arb_prop_value(u),
        },
        1 => {
            let len = u.int_in_range(0..=70).unwrap_or(0);
            let homogeneous = u.arbitrary().unwrap_or(true);
            let kind = u.int_in_range(0..=3).unwrap_or(0);
            let mut values = Vec::with_capacity(len);
            for _ in 0..len {
                if homogeneous {
                    let v = match kind {
                        0 => PropertyValue::String(arb_str(u, 32)),
                        1 => PropertyValue::Int(arb_i64_edge(u)),
                        2 => PropertyValue::Float(arb_f64_edge(u)),
                        _ => PropertyValue::Bool(u.arbitrary().unwrap_or(false)),
                    };
                    values.push(v);
                } else {
                    values.push(arb_prop_value(u));
                }
            }
            PropertyPredicate::In { key: arb_str(u, 32), values }
        }
        2 => {
            let branches = u.int_in_range(0..=10).unwrap_or(0);
            let mut children = Vec::with_capacity(branches);
            for _ in 0..branches {
                children.push(arb_f3_predicate(u, depth + 1));
            }
            PropertyPredicate::And(children)
        }
        _ => {
            let branches = u.int_in_range(0..=10).unwrap_or(0);
            let mut children = Vec::with_capacity(branches);
            for _ in 0..branches {
                children.push(arb_f3_predicate(u, depth + 1));
            }
            PropertyPredicate::Or(children)
        }
    }
}

fuzz_target!(|data: &[u8]| {
    if data.is_empty() {
        return;
    }
    let mut u = Unstructured::new(data);

    // 1. Token parsers on arbitrary strings.
    let token = arb_str(&mut u, 32);
    if let Some(op) = PropertyComparisonOp::parse(&token) {
        assert_eq!(PropertyComparisonOp::parse(op.as_str()), Some(op));
    }
    if let Some(cls) = PropertyEntityClass::parse(&token) {
        assert_eq!(PropertyEntityClass::parse(cls.as_str()), Some(cls));
    }
    if let Some(role) = ProjectionRole::from_str_opt(&token) {
        assert_eq!(ProjectionRole::from_str_opt(role.as_str()), Some(role));
    }
    if let Some(ready) = DenseReadiness::from_str_opt(&token) {
        assert_eq!(DenseReadiness::from_str_opt(ready.as_str()), Some(ready));
    }

    // 2. Build PropertyMap with edge values and F3 predicate trees (Compare/In/And/Or).
    let map_len = u.int_in_range(0..=8).unwrap_or(0);
    let mut props = PropertyMap::new();
    for _ in 0..map_len {
        props.insert(arb_str(&mut u, 32), arb_prop_value(&mut u));
    }

    let pred_count = u.int_in_range(0..=12).unwrap_or(0);
    let mut preds = Vec::with_capacity(pred_count);
    for _ in 0..pred_count {
        preds.push(arb_f3_predicate(&mut u, 0));
    }

    let mut sf = SearchFilter::default();
    sf.property_predicates = preds.clone();
    let _ = ReadContextV1::new(ReadView::default(), sf.clone());

    // 3. Exercise ResolvedGraphEvidenceV1 JSON encoding with fuzzed properties.
    if let (Ok(art_rev), Ok(src_rev), Ok(hash)) = (
        ArtifactRevisionId::new("art-rev-1"),
        SourceRevisionId::new("src-rev-1"),
        CanonicalHash::sha256("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"),
    ) {
        let resolved = ResolvedGraphEvidenceV1 {
            schema_version: 1,
            artifact_revision_id: art_rev,
            artifact: GraphEvidenceArtifactV1::Node {
                logical_id: "n1".to_string(),
                kind: "note".to_string(),
                body: "hello".to_string(),
                properties: Some(props.clone()),
            },
            source_id: "src-1".to_string(),
            source_version_id: "sv-1".to_string(),
            source_revision_id: src_rev,
            locator: SourceLocator::whole_body(),
            canonical_source_body: "hello".to_string(),
            evidence_text: "hello".to_string(),
            canonical_source_hash: hash,
            effective_valid_at: 1_700_000_000,
            artifact_lifecycle: EvidenceArtifactLifecycleV1::Node {
                state: LifecycleState::Active,
                superseded: false,
            },
            source_lifecycle_state: LifecycleState::Active,
            dependency: None,
        };
        let _ = encode_resolved_graph_evidence_v1(&resolved);
    }

    // 4. Exercise live Engine property writes, filter lowering, ProjectionSpec validation,
    //    ActiveOnly + P3 unchanged-body vector reuse, and ActivateStagedSource property cutover.
    let mode = u.int_in_range(0..=4).unwrap_or(0);
    if mode <= 2 {
        let mut guard = fixture().lock().unwrap_or_else(|p| p.into_inner());
        match mode {
            0 => {
                // Bounded superseding write on logical_id "fuzz-prop" to keep table tiny.
                if guard.writes < 256 {
                    if let Ok(src) = SourceId::new("fuzz-prop-src") {
                        let write = PreparedWrite::Node {
                            kind: "note".to_string(),
                            body: r#"{"p_int":1,"p_str":"ok"}"#.to_string(),
                            source_id: src,
                            logical_id: Some(format!("prop-{}", guard.writes % 8)),
                            state: InitialState::Active,
                            reason: None,
                            valid_from: None,
                            valid_until: None,
                            properties: Some(props),
                        };
                        if guard.engine.write(&[write]).is_ok() {
                            guard.writes += 1;
                        }
                    }
                }
                let filter =
                    Filter { terms: preds.into_iter().map(FilterTerm::Property).collect() };
                let _ = guard.engine.read_list_filter("note", &filter, 16, &ReadView::default());
            }
            1 => {
                let search_res = guard.engine.search_filtered("ok", Some(sf.clone()));
                let text_res = guard.engine.search_text_only_filtered(
                    "ok",
                    Some(sf.clone()),
                    &ReadView::default(),
                    50,
                );
                if let (Ok(h), Ok(t)) = (search_res, text_res) {
                    let h_ids: BTreeSet<_> =
                        h.results.iter().map(|r| r.id.value.as_str()).collect();
                    let t_ids: BTreeSet<_> =
                        t.results.iter().map(|r| r.id.value.as_str()).collect();
                    assert_eq!(
                        h_ids, t_ids,
                        "hybrid and text-only search must agree on F3 predicates"
                    );
                }
                if let Ok(ctx) = ReadContextV1::new(ReadView::default(), sf) {
                    if let Ok(frozen) = guard.engine.freeze_read_context(&ctx) {
                        assert!(frozen.token.len() <= 1024);
                        let _ = guard.engine.read_canonical_page(
                            "note",
                            &frozen,
                            &fathomdb_engine::PageRequestV1 {
                                schema_version: 1,
                                limit: 16,
                                cursor: None,
                            },
                        );
                    }
                }
            }
            _ => {
                // Fuzz ProjectionSpec validation (invalid combinations must fail closed).
                let mut roles = BTreeSet::new();
                if u.arbitrary().unwrap_or(false) {
                    roles.insert(ProjectionRole::Filterable);
                }
                if u.arbitrary().unwrap_or(false) {
                    roles.insert(ProjectionRole::Rankable);
                }
                if u.arbitrary().unwrap_or(false) {
                    roles.insert(ProjectionRole::Searchable);
                }
                let fts = if u.arbitrary().unwrap_or(false) {
                    Some(ProjectionFts {
                        tokenizer: if u.arbitrary().unwrap_or(false) {
                            Some(arb_str(&mut u, 32))
                        } else {
                            None
                        },
                    })
                } else {
                    None
                };
                let vector = if u.arbitrary().unwrap_or(false) {
                    Some(ProjectionVector {
                        embedder: if u.arbitrary().unwrap_or(false) {
                            Some(arb_str(&mut u, 32))
                        } else {
                            None
                        },
                        dense_readiness: None,
                        kinds: if u.arbitrary().unwrap_or(false) {
                            Some(vec![arb_str(&mut u, 24)])
                        } else {
                            None
                        },
                    })
                } else {
                    None
                };
                let source = if u.arbitrary().unwrap_or(false) {
                    let segs = u.int_in_range(0..=4).unwrap_or(0);
                    Some((0..segs).map(|_| arb_str(&mut u, 24)).collect())
                } else {
                    None
                };
                let entity_class = if u.arbitrary().unwrap_or(true) {
                    PropertyEntityClass::Node
                } else {
                    PropertyEntityClass::Edge
                };
                let spec = ProjectionSpec {
                    name: arb_str(&mut u, 40),
                    roles,
                    fts,
                    vector,
                    source,
                    entity_class,
                };
                // Always also pass a drop list targeting a nonexistent/fuzzed target to test validation.
                let drop_target = ProjectionTarget::new(arb_str(&mut u, 24), entity_class);
                // Keep our seeded baseline specs intact by rejecting specs that would modify them unless invalid.
                if !matches!(spec.name.as_str(), "p_int" | "p_flt" | "p_str" | "p_bool")
                    && !matches!(drop_target.name.as_str(), "p_int" | "p_flt" | "p_str" | "p_bool")
                {
                    let _ = guard.engine.configure_projections(&[spec], &[drop_target]);
                }
            }
        }
    } else if mode == 3 {
        // ActiveOnly + P3 unchanged-body vector reuse & P2 inline retirement with fuzzed properties.
        let mut guard = active_only_fixture().lock().unwrap_or_else(|p| p.into_inner());
        guard.seq = guard.seq.wrapping_add(1);
        let seq = guard.seq;
        if guard.writes < 256 {
            if let Ok(src) = SourceId::new("fuzz-ao-src") {
                let reuse_body = u.arbitrary().unwrap_or(true);
                let body = if reuse_body {
                    "active only unchanged body for p3 reuse".to_string()
                } else {
                    format!("active only mutated body {seq}")
                };
                let write_props = if u.arbitrary().unwrap_or(true) {
                    PropertyMap::from([
                        ("p_int".to_string(), PropertyValue::Int((seq % 17) as i64)),
                        (
                            "p_str".to_string(),
                            PropertyValue::String(if reuse_body {
                                "reused".to_string()
                            } else {
                                "mutated".to_string()
                            }),
                        ),
                        ("p_bool".to_string(), PropertyValue::Bool(reuse_body)),
                    ])
                } else {
                    props
                };
                let write = PreparedWrite::Node {
                    kind: "note".to_string(),
                    body,
                    source_id: src,
                    logical_id: Some(format!("ao-prop-{}", seq % 4)),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: None,
                    valid_until: None,
                    properties: Some(write_props),
                };
                if guard.engine.write(&[write]).is_ok() {
                    guard.writes += 1;
                    let _ = guard.engine.drain(5_000);
                    if guard.writes % 16 == 0 {
                        let _ = guard.engine.compact(64);
                    }
                }
            }
        }
        let _ = guard.engine.search_filtered("active", Some(sf));
        let filter = Filter { terms: preds.into_iter().map(FilterTerm::Property).collect() };
        let _ = guard.engine.read_list_filter("note", &filter, 16, &ReadView::default());
    } else {
        // ActivateStagedSource property cutover under ActiveOnly + deterministic mock embedder.
        let mut guard = active_only_fixture().lock().unwrap_or_else(|p| p.into_inner());
        guard.seq = guard.seq.wrapping_add(1);
        let seq = guard.seq;
        if guard.writes < 256 {
            let parent_lid = format!("staged-parent-{seq}");
            let parent_rev_str = format!("rev-parent-{seq}");
            let chunk_lid = format!("staged-chunk-{seq}");
            let chunk_rev_str = format!("rev-chunk-{seq}");
            let src_id_str = format!("staged-src-{seq}");
            let sv_str = format!("sv-{seq}");
            let parent_body = format!("cutover parent document {seq}");
            let parent_hash_hex: String =
                Sha256::digest(parent_body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
            let chunk_body = format!("cutover chunk body {seq}");
            let mut chunk_props = if u.arbitrary().unwrap_or(true) {
                PropertyMap::from([
                    ("p_int".to_string(), PropertyValue::Int((seq % 31) as i64)),
                    ("p_str".to_string(), PropertyValue::String(format!("v{seq}"))),
                    ("p_bool".to_string(), PropertyValue::Bool(seq % 2 == 0)),
                ])
            } else {
                props
            };
            chunk_props.insert("parent_id".to_string(), PropertyValue::String(parent_lid.clone()));

            if let (Ok(src), Ok(p_rev), Ok(c_rev), Ok(sv), Ok(s_rev), Ok(hash), Ok(dep)) = (
                SourceId::new(&src_id_str),
                ArtifactRevisionId::new(&parent_rev_str),
                ArtifactRevisionId::new(&chunk_rev_str),
                SourceVersionId::new(&sv_str),
                SourceRevisionId::new(&parent_rev_str),
                CanonicalHash::sha256(&parent_hash_hex),
                SourceDependencyRegistrationV1::new(
                    format!("fuzz-dep-{seq}"),
                    &parent_rev_str,
                    &chunk_rev_str,
                ),
            ) {
                let stage_ops = vec![
                    ActuationOperationV1::PutCanonicalNode(ProvenancedNodeV1 {
                        kind: "parent_doc".to_string(),
                        body: parent_body,
                        source_id: src.clone(),
                        logical_id: Some(parent_lid.clone()),
                        state: InitialState::Pending,
                        reason: None,
                        valid_from: None,
                        valid_until: None,
                        properties: Some(PropertyMap::from([(
                            "p_str".to_string(),
                            PropertyValue::String("parent".to_string()),
                        )])),
                        provenance: WriteProvenanceV1::canonical(p_rev, sv.clone()),
                    }),
                    ActuationOperationV1::PutDerivedNode(ProvenancedNodeV1 {
                        kind: "chunk".to_string(),
                        body: chunk_body,
                        source_id: src,
                        logical_id: Some(chunk_lid),
                        state: InitialState::Pending,
                        reason: None,
                        valid_from: None,
                        valid_until: None,
                        properties: Some(chunk_props),
                        provenance: WriteProvenanceV1::derived(
                            c_rev,
                            sv,
                            s_rev,
                            SourceLocator::whole_body(),
                            hash,
                        ),
                    }),
                    ActuationOperationV1::RegisterSourceDependency(dep),
                ];
                if let Ok(stage_batch) =
                    ActuationBatchV1::new(format!("fuzz-stage-{seq}"), stage_ops)
                {
                    if guard.engine.actuate(stage_batch).is_ok() {
                        guard.writes += 1;
                        let drain_first = u.arbitrary().unwrap_or(true);
                        if drain_first {
                            let _ = guard.engine.drain(5_000);
                        }
                        if let Ok(mut act) =
                            ActivateStagedSourceV1::new(&parent_lid, &parent_rev_str)
                        {
                            if let Some((prev_lid, prev_rev)) = guard.active_parent.clone() {
                                if let Ok(with_sup) = act.clone().with_supersede(prev_lid, prev_rev)
                                {
                                    act = with_sup;
                                }
                            }
                            act = act.with_require_embedded(u.arbitrary().unwrap_or(true));
                            if let Ok(cut_batch) = ActuationBatchV1::new(
                                format!("fuzz-cutover-{seq}"),
                                vec![ActuationOperationV1::ActivateStagedSource(act)],
                            ) {
                                if guard.engine.actuate(cut_batch).is_ok() {
                                    guard.active_parent = Some((parent_lid, parent_rev_str));
                                    guard.writes += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
        let _ = guard.engine.search_filtered("cutover", Some(sf));
        let filter = Filter { terms: preds.into_iter().map(FilterTerm::Property).collect() };
        let _ = guard.engine.read_list_filter("chunk", &filter, 16, &ReadView::default());
    }
});
