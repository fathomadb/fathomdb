use rusqlite::Connection;
use sha2::{Digest, Sha256};

use super::authority;
use super::codec::{Payload, QueryVectorEvidenceBinding};
use super::{EvidenceArmV1, EvidenceErrorV1, SCHEMA_VERSION};
use crate::errors::EngineError;
use crate::frozen_read::{FrozenReadBinding, FrozenReadContextV1, ReadSurface};
use crate::fusion::FusionOwnership;
use crate::projection_generation::ProjectionGenerationId;
use crate::scope::ScopePredicate;
use crate::search_types::{CapturedGraphOrigin, GraphArmSeedSource};

struct HmacStream {
    inner: Sha256,
    outer: [u8; 64],
}
impl HmacStream {
    fn new(key: &[u8], domain: &[u8]) -> Result<Self, EngineError> {
        if key.len() != 32 {
            return Err(EngineError::Storage);
        }
        let mut inner_pad = [0x36u8; 64];
        let mut outer = [0x5cu8; 64];
        for (index, byte) in key.iter().enumerate() {
            inner_pad[index] ^= byte;
            outer[index] ^= byte;
        }
        let mut inner = Sha256::new();
        inner.update(inner_pad);
        inner.update(domain);
        Ok(Self { inner, outer })
    }
    fn bytes(&mut self, bytes: &[u8]) {
        self.inner.update(bytes);
    }
    fn text(&mut self, text: &str) -> Result<(), EngineError> {
        self.bytes(&u32::try_from(text.len()).map_err(|_| EngineError::Storage)?.to_le_bytes());
        self.bytes(text.as_bytes());
        Ok(())
    }
    fn optional_u32(&mut self, value: Option<u32>) {
        self.bytes(&[u8::from(value.is_some())]);
        if let Some(value) = value {
            self.bytes(&value.to_le_bytes());
        }
    }
    fn f64(&mut self, value: f64) -> Result<(), EngineError> {
        if !value.is_finite() {
            return Err(EngineError::Storage);
        }
        self.bytes(&value.to_bits().to_le_bytes());
        Ok(())
    }
    fn optional_f64(&mut self, value: Option<f64>) -> Result<(), EngineError> {
        self.bytes(&[u8::from(value.is_some())]);
        if let Some(value) = value {
            self.f64(value)?;
        }
        Ok(())
    }
    fn finish(self) -> [u8; 32] {
        let mut outer = Sha256::new();
        outer.update(self.outer);
        outer.update(self.inner.finalize());
        outer.finalize().into()
    }
}

pub(super) struct MintWitness {
    hash: HmacStream,
    binding: FrozenReadBinding,
    edges: bool,
    count: u32,
    seen: u32,
}
impl MintWitness {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn begin(
        connection: &Connection,
        context: &FrozenReadContextV1,
        scope: &ScopePredicate,
        key: &[u8],
        generation: &ProjectionGenerationId,
        physical: [u8; 32],
        ownership: &[FusionOwnership],
        database_commitment: &[u8; 32],
        context_commitment: &[u8; 32],
        query_vector_binding: Option<QueryVectorEvidenceBinding>,
    ) -> Result<Self, EngineError> {
        let binding =
            authority::authenticate_surface(connection, context, scope, ReadSurface::EvidenceNode)?;
        let edges = ownership.iter().any(|owner| matches!(owner, FusionOwnership::CanonicalEdge));
        if edges {
            authority::checkpoint(
                connection,
                context,
                &binding,
                scope,
                ReadSurface::EvidenceGraph,
            )?;
        }
        generation_exists(connection, generation)?;
        let count = u32::try_from(ownership.len()).map_err(|_| EngineError::Storage)?;
        let mut hash = HmacStream::new(key, b"fathomdb.grouped.evidence-sequence.v1\0")?;
        hash.bytes(&[1]); // Existing frozen ranked-evidence route, never a graph route.
        hash.bytes(&physical);
        hash.bytes(&count.to_le_bytes());
        hash.bytes(database_commitment);
        hash.bytes(context_commitment);
        match query_vector_binding {
            None => hash.bytes(&[0]),
            Some(binding) => {
                hash.bytes(&[1]);
                hash.bytes(&binding.request_commitment);
                hash.bytes(&binding.profile_mean_commitment);
            }
        }
        hash.text(generation.as_str())?;
        Ok(Self { hash, binding, edges, count, seen: 0 })
    }
    pub(super) fn before_subject(
        &self,
        connection: &Connection,
        context: &FrozenReadContextV1,
        scope: &ScopePredicate,
        owner: FusionOwnership,
    ) -> Result<(), EngineError> {
        if matches!(owner, FusionOwnership::CanonicalEdge) {
            authority::checkpoint(
                connection,
                context,
                &self.binding,
                scope,
                ReadSurface::EvidenceGraph,
            )?;
        }
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn subject(
        &mut self,
        connection: &Connection,
        context: &FrozenReadContextV1,
        scope: &ScopePredicate,
        artifact_revision_id: &str,
        authorize: impl FnOnce() -> Result<(), EngineError>,
        payload: &Payload,
        generation: &ProjectionGenerationId,
        index: usize,
    ) -> Result<(), EngineError> {
        if payload.arm == EvidenceArmV1::GraphArm
            || payload.graph_origin.is_some()
            || payload.graph_edge_commitment.is_some()
        {
            return Err(EvidenceErrorV1::unavailable().into());
        }
        authorize()?;
        let index = u32::try_from(index).map_err(|_| EngineError::Storage)?;
        if index != self.seen || self.seen >= self.count {
            return Err(EngineError::Storage);
        }
        self.hash.bytes(&index.to_le_bytes()); // occurrence ordinal
        self.hash.bytes(&index.to_le_bytes()); // final sidecar result_index
        self.hash.text(artifact_revision_id)?;
        stable_payload(&mut self.hash, payload, generation)?;
        self.seen += 1;
        if matches!(payload.artifact_class, super::EvidenceArtifactClassV1::Edge) {
            authority::checkpoint(
                connection,
                context,
                &self.binding,
                scope,
                ReadSurface::EvidenceGraph,
            )?;
        }
        Ok(())
    }
    pub(super) fn finish(
        self,
        connection: &Connection,
        context: &FrozenReadContextV1,
        scope: &ScopePredicate,
        generation: &ProjectionGenerationId,
    ) -> Result<[u8; 32], EngineError> {
        if self.seen != self.count {
            return Err(EngineError::Storage);
        }
        generation_exists(connection, generation)?;
        authority::checkpoint(
            connection,
            context,
            &self.binding,
            scope,
            ReadSurface::EvidenceNode,
        )?;
        if self.edges {
            authority::checkpoint(
                connection,
                context,
                &self.binding,
                scope,
                ReadSurface::EvidenceGraph,
            )?;
        }
        Ok(self.hash.finish())
    }
}
fn generation_exists(
    connection: &Connection,
    generation: &ProjectionGenerationId,
) -> Result<(), EngineError> {
    let exists: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM _fathomdb_projection_generations WHERE generation_id=?1)",
            [generation.as_str()],
            |row| row.get(0),
        )
        .map_err(|_| EngineError::Storage)?;
    if !exists {
        return Err(EvidenceErrorV1::unavailable().into());
    }
    Ok(())
}
fn stable_payload(
    hash: &mut HmacStream,
    payload: &Payload,
    generation: &ProjectionGenerationId,
) -> Result<(), EngineError> {
    hash.bytes(&SCHEMA_VERSION.to_le_bytes());
    hash.bytes(&[payload.artifact_class.tag()]);
    hash.bytes(&payload.write_cursor.to_le_bytes());
    hash.bytes(&payload.effective_valid_at.to_le_bytes());
    for commitment in [
        &payload.database_commitment,
        &payload.context_commitment,
        &payload.artifact_commitment,
        &payload.source_commitment,
        &payload.locator_commitment,
        &payload.hash_commitment,
    ] {
        hash.bytes(commitment);
    }
    hash.bytes(&[payload.arm.tag()]);
    let contribution = &payload.contribution;
    hash.bytes(&contribution.schema_version.to_le_bytes());
    hash.optional_u32(contribution.vector_rank);
    hash.optional_u32(contribution.text_rank);
    hash.optional_u32(contribution.graph_rank);
    hash.f64(contribution.fused_score)?;
    hash.optional_f64(contribution.ce_score)?;
    hash.f64(contribution.blended_score)?;
    hash.optional_f64(contribution.importance)?;
    hash.optional_f64(contribution.confidence)?;
    match &payload.graph_origin {
        None => hash.bytes(&[0]),
        Some(CapturedGraphOrigin::EdgeSeed { edge_cursor }) => {
            hash.bytes(&[1, GraphArmSeedSource::EdgeFts.tag()]);
            hash.bytes(&edge_cursor.to_le_bytes());
        }
        Some(CapturedGraphOrigin::Traversal { edge_cursor, hop_count, seed_source }) => {
            hash.bytes(&[2, seed_source.tag()]);
            hash.bytes(&edge_cursor.to_le_bytes());
            hash.bytes(&hop_count.to_le_bytes());
        }
    }
    hash.bytes(&[u8::from(payload.graph_edge_commitment.is_some())]);
    if let Some(commitment) = &payload.graph_edge_commitment {
        hash.bytes(commitment);
    }
    match payload.query_vector_binding {
        None => hash.bytes(&[0]),
        Some(binding) => {
            hash.bytes(&[1]);
            hash.bytes(&binding.request_commitment);
            hash.bytes(&binding.profile_mean_commitment);
        }
    }
    hash.text(generation.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EvidenceContributionV1;
    use proptest::prelude::*;

    fn payload() -> Payload {
        Payload {
            artifact_class: super::super::EvidenceArtifactClassV1::Node,
            write_cursor: 7,
            effective_valid_at: 123,
            database_commitment: [1; 32],
            context_commitment: [2; 32],
            artifact_commitment: [3; 32],
            source_commitment: [4; 32],
            locator_commitment: [5; 32],
            hash_commitment: [6; 32],
            generation_nonce: [7; 16],
            generation_ciphertext: vec![8; 16],
            arm: EvidenceArmV1::Text,
            contribution: EvidenceContributionV1 {
                schema_version: 1,
                vector_rank: None,
                text_rank: Some(0),
                graph_rank: None,
                fused_score: 0.,
                ce_score: Some(0.5),
                blended_score: 0.25,
                importance: None,
                confidence: None,
            },
            graph_origin: None,
            graph_edge_commitment: None,
            query_vector_binding: None,
        }
    }
    fn witness_digest(payload: &Payload, generation: &str, key: &[u8]) -> [u8; 32] {
        let mut hash = HmacStream::new(key, b"test.stable-payload.v1\0").unwrap();
        stable_payload(&mut hash, payload, &ProjectionGenerationId::new(generation).unwrap())
            .unwrap();
        hash.finish()
    }
    #[test]
    fn stable_payload_binds_every_authority_field_and_only_excludes_fresh_generation_protection() {
        let original = payload();
        let base = witness_digest(&original, "pgen1:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", &[9; 32]);
        let edits: &[fn(&mut Payload)] = &[
            |p| p.artifact_class = super::super::EvidenceArtifactClassV1::Edge,
            |p| p.write_cursor += 1,
            |p| p.effective_valid_at += 1,
            |p| p.database_commitment[0] ^= 1,
            |p| p.context_commitment[0] ^= 1,
            |p| p.artifact_commitment[0] ^= 1,
            |p| p.source_commitment[0] ^= 1,
            |p| p.locator_commitment[0] ^= 1,
            |p| p.hash_commitment[0] ^= 1,
            |p| p.arm = EvidenceArmV1::Vector,
            |p| p.contribution.schema_version += 1,
            |p| p.contribution.vector_rank = Some(0),
            |p| p.contribution.text_rank = None,
            |p| p.contribution.graph_rank = Some(0),
            |p| p.contribution.fused_score = -0.,
            |p| p.contribution.ce_score = None,
            |p| p.contribution.blended_score = 0.5,
            |p| p.contribution.importance = Some(0.),
            |p| p.contribution.confidence = Some(0.),
            |p| p.graph_origin = Some(CapturedGraphOrigin::EdgeSeed { edge_cursor: 11 }),
            |p| {
                p.graph_origin = Some(CapturedGraphOrigin::Traversal {
                    edge_cursor: 11,
                    hop_count: 1,
                    seed_source: GraphArmSeedSource::EdgeFts,
                })
            },
            |p| p.graph_edge_commitment = Some([11; 32]),
            |p| {
                p.query_vector_binding = Some(QueryVectorEvidenceBinding {
                    request_commitment: [12; 32],
                    profile_mean_commitment: [13; 32],
                })
            },
        ];
        for edit in edits {
            let mut changed = original.clone();
            edit(&mut changed);
            assert_ne!(
                base,
                witness_digest(&changed, "pgen1:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", &[9; 32])
            );
        }
        let mut fresh = original.clone();
        fresh.generation_nonce = [99; 16];
        fresh.generation_ciphertext = vec![100; 32];
        assert_eq!(
            base,
            witness_digest(&fresh, "pgen1:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", &[9; 32])
        );
        assert_ne!(
            base,
            witness_digest(&original, "pgen1:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", &[9; 32])
        );
        assert_ne!(
            base,
            witness_digest(&original, "pgen1:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", &[10; 32])
        );
    }
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(32))]
        #[test]
        fn streamed_hmac_matches_existing_hmac_for_every_chunk_boundary(
            bytes in prop::collection::vec(any::<u8>(),0..2048),split in 0usize..2048,key in any::<[u8;32]>(),
        ) {
            let split=split.min(bytes.len());let mut hash=HmacStream::new(&key,b"fathomdb.grouped.test.v1\0").unwrap();
            hash.bytes(&bytes[..split]);hash.bytes(&bytes[split..]);
            prop_assert_eq!(hash.finish(),crate::frozen_read::hmac_sha256(&key,b"fathomdb.grouped.test.v1\0",&bytes));
        }
    }

    #[test]
    fn mint_witness_phased_pre_post_generation_and_graph_origin_drift_withhold_proof() {
        use crate::{
            ArtifactRevisionId, CanonicalHash, Engine, InitialState, PreparedWrite,
            ProvenancedEdgeV1, ProvenancedNodeV1, ReadContextV1, ReadView, SearchFilter, SourceId,
            SourceRevisionId, SourceVersionId, TestEmbedderChoice, WriteProvenanceV1,
        };
        use std::sync::Arc;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("witness-phased.sqlite");
        let engine = Engine::open_with_test_choice_for_test(
            &path,
            TestEmbedderChoice::Caller(Arc::new(fathomdb_embedder::NoopEmbedder::default())),
        )
        .unwrap()
        .engine;
        let body = "phased witness canonical source";
        let hash = crate::canonical_body_hash(body);
        engine
            .write(&[
                PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                    kind: "doc".into(),
                    body: body.into(),
                    logical_id: Some("n1".into()),
                    source_id: SourceId::new("witness-phased").unwrap(),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: Some(100),
                    valid_until: Some(4_000_000_000),
                    properties: None,
                    provenance: WriteProvenanceV1::canonical(
                        ArtifactRevisionId::new("n1-r1").unwrap(),
                        SourceVersionId::new("v1").unwrap(),
                    ),
                }),
                PreparedWrite::ProvenancedNode(ProvenancedNodeV1 {
                    kind: "doc".into(),
                    body: "endpoint two".into(),
                    logical_id: Some("n2".into()),
                    source_id: SourceId::new("witness-phased").unwrap(),
                    state: InitialState::Active,
                    reason: None,
                    valid_from: Some(100),
                    valid_until: Some(4_000_000_000),
                    properties: None,
                    provenance: WriteProvenanceV1::canonical(
                        ArtifactRevisionId::new("n2-r1").unwrap(),
                        SourceVersionId::new("v2").unwrap(),
                    ),
                }),
                PreparedWrite::ProvenancedEdge(ProvenancedEdgeV1 {
                    kind: "rel".into(),
                    from: "n1".into(),
                    to: "n2".into(),
                    source_id: SourceId::new("witness-phased").unwrap(),
                    logical_id: Some("e1".into()),
                    body: Some("edge body".into()),
                    t_valid: Some(100),
                    t_invalid: Some(4_000_000_000),
                    confidence: None,
                    extractor_model_id: None,
                    temporal_fallback: None,
                    properties: None,
                    provenance: WriteProvenanceV1::derived(
                        ArtifactRevisionId::new("e1-r1").unwrap(),
                        SourceVersionId::new("v1").unwrap(),
                        SourceRevisionId::new("n1-r1").unwrap(),
                        crate::SourceLocator::whole_body(),
                        CanonicalHash::sha256(hash).unwrap(),
                    ),
                }),
            ])
            .unwrap();
        engine.drain(30_000).unwrap();

        let frozen = engine
            .freeze_read_context(
                &ReadContextV1::new(
                    ReadView { valid_as_of: Some(1_700_000_000), ..ReadView::default() },
                    SearchFilter::default(),
                )
                .unwrap(),
            )
            .unwrap();
        let conn = rusqlite::Connection::open(&path).unwrap();
        let scope = ScopePredicate::unscoped();
        let (_, key) = crate::frozen_read::page_cursor_material(&conn).unwrap();
        let generation = crate::projection_generation::current_generation_id(&conn).unwrap();
        let missing_gen =
            ProjectionGenerationId::new("pgen1:deadbeefdeadbeefdeadbeefdeadbeef").unwrap();
        let edge_cursor: u64 = conn
            .query_row("SELECT write_cursor FROM canonical_edges WHERE logical_id='e1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        let stored_edge = super::super::ranked::load_stored(
            &conn,
            &scope,
            super::super::EvidenceArtifactClassV1::Edge,
            edge_cursor,
            frozen.effective_valid_at,
            false,
        )
        .unwrap();

        // (a) Unavailable/deleted generation refuses MintWitness::begin.
        assert!(MintWitness::begin(
            &conn,
            &frozen,
            &scope,
            &key,
            &missing_gen,
            [1; 32],
            &[FusionOwnership::CanonicalEdge],
            &[2; 32],
            &[3; 32],
            None,
        )
        .is_err());

        // (b) Unexpected GraphArm / graph_origin / graph_edge_commitment refuses MintWitness::subject.
        let mut witness = MintWitness::begin(
            &conn,
            &frozen,
            &scope,
            &key,
            &generation,
            [1; 32],
            &[FusionOwnership::CanonicalEdge],
            &[2; 32],
            &[3; 32],
            None,
        )
        .unwrap();
        let mut bad_payload = payload();
        bad_payload.artifact_class = super::super::EvidenceArtifactClassV1::Edge;
        bad_payload.write_cursor = edge_cursor;
        bad_payload.arm = EvidenceArmV1::GraphArm;
        assert!(witness
            .subject(
                &conn,
                &frozen,
                &scope,
                &stored_edge.artifact_revision_id,
                || super::super::ranked::authorize_stored_subject(
                    &conn,
                    &stored_edge,
                    bad_payload.artifact_class,
                    bad_payload.write_cursor,
                    &frozen,
                )
                .map(|_| ()),
                &bad_payload,
                &generation,
                0,
            )
            .is_err());

        // (c) Post-subject generation unavailability refuses MintWitness::finish.
        let mut witness = MintWitness::begin(
            &conn,
            &frozen,
            &scope,
            &key,
            &generation,
            [1; 32],
            &[FusionOwnership::CanonicalEdge],
            &[2; 32],
            &[3; 32],
            None,
        )
        .unwrap();
        let mut ok_payload = payload();
        ok_payload.artifact_class = super::super::EvidenceArtifactClassV1::Edge;
        ok_payload.write_cursor = edge_cursor;
        ok_payload.arm = EvidenceArmV1::TextEdge;
        witness.before_subject(&conn, &frozen, &scope, FusionOwnership::CanonicalEdge).unwrap();
        witness
            .subject(
                &conn,
                &frozen,
                &scope,
                &stored_edge.artifact_revision_id,
                || {
                    super::super::ranked::authorize_stored_subject(
                        &conn,
                        &stored_edge,
                        ok_payload.artifact_class,
                        ok_payload.write_cursor,
                        &frozen,
                    )
                    .map(|_| ())
                },
                &ok_payload,
                &generation,
                0,
            )
            .unwrap();
        assert!(witness.finish(&conn, &frozen, &scope, &missing_gen).is_err());

        // (d) Phased pre/post edge write race between begin and before_subject/finish refuses.
        let witness = MintWitness::begin(
            &conn,
            &frozen,
            &scope,
            &key,
            &generation,
            [1; 32],
            &[FusionOwnership::CanonicalEdge],
            &[2; 32],
            &[3; 32],
            None,
        )
        .unwrap();
        engine
            .write(&[PreparedWrite::Edge {
                kind: "other".into(),
                from: "n2".into(),
                to: "n1".into(),
                source_id: SourceId::new("witness-phased").unwrap(),
                logical_id: Some("race-edge".into()),
                body: None,
                t_valid: None,
                t_invalid: None,
                confidence: None,
                extractor_model_id: None,
                temporal_fallback: None,
                properties: None,
            }])
            .unwrap();
        assert!(witness
            .before_subject(&conn, &frozen, &scope, FusionOwnership::CanonicalEdge)
            .is_err());
        engine.close().unwrap();
    }
}
