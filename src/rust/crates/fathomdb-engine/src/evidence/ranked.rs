use rusqlite::{Connection, OptionalExtension};
use std::collections::HashMap;

use super::codec::{
    decode_token, encode_token, keyed, locator_bytes, protect_generation, random_nonce, slice,
    Payload, QueryVectorEvidenceBinding,
};
use super::{
    EvidenceArmV1, EvidenceArtifactClassV1, EvidenceArtifactLifecycleV1, EvidenceContributionV1,
    EvidenceErrorReasonV1, EvidenceErrorV1, EvidenceGraphOriginV1, EvidenceProjectionOriginV1,
    EvidenceRefV1, EvidenceResolveManyItemV1, EvidenceResolveRequestV1, EvidenceSearchResultV1,
    EvidenceSidecarEntryV1, ResolvedEvidenceV1, SCHEMA_VERSION, TOKEN_MAX_BYTES,
};
use crate::dependency::{
    load_persisted_canonical_source_with_verified_hash, validate_dependency_chain,
    validate_dependency_chain_with_verified_hash, validate_persisted_dependency_row,
    DependencyValidationMode, SourceDependencyV1, VerifiedSourceBody,
};
use crate::dependency_closure::active_barrier_for_source;
use crate::errors::EngineError;
use crate::filter::{
    edge_fts_hit_passes_filter, text_hit_passes_filter, text_hit_passes_filter_view, SearchFilter,
};
use crate::frozen_read::{self, FrozenReadContextV1};
use crate::identity::{ArtifactRevisionId, CanonicalHash, DependencyId, SourceRevisionId};
use crate::projection_generation::{current_generation_id, ProjectionGenerationId};
use crate::properties::{decode_properties_json, PropertyMap};
use crate::provenance::SourceLocator;
use crate::record_lifecycle::LifecycleState;
use crate::search_types::{
    CapturedGraphOrigin, GraphArmSeedSource, SearchResult, SoftFallbackBranch,
};
use crate::temporal::ReadView;
use crate::write_commit::canonical_body_hash;

const DATABASE_DOMAIN: &[u8] = b"fathomdb.evidence.database.v1\0";
const CONTEXT_DOMAIN: &[u8] = b"fathomdb.evidence.context.v1\0";
const ARTIFACT_DOMAIN: &[u8] = b"fathomdb.evidence.artifact.v1\0";
const SOURCE_DOMAIN: &[u8] = b"fathomdb.evidence.source.v1\0";
const LOCATOR_DOMAIN: &[u8] = b"fathomdb.evidence.locator.v1\0";
const HASH_DOMAIN: &[u8] = b"fathomdb.evidence.hash.v1\0";
const GRAPH_EDGE_DOMAIN: &[u8] = b"fathomdb.evidence.graph-edge.v1\0";
const QUERY_VECTOR_REQUEST_DOMAIN: &[u8] = b"fathomdb.evidence.query_vector_request.v1\0";
const PROFILE_MEAN_DOMAIN: &[u8] = b"fathomdb.evidence.profile_mean.v1\0";

#[derive(Clone, Debug)]
pub(super) struct StoredEvidence {
    pub(super) scope: String,
    pub(super) artifact_revision_id: String,
    pub(super) completeness: String,
    pub(super) logical_id: Option<String>,
    pub(super) artifact_kind: String,
    artifact_state: Option<String>,
    artifact_superseded: bool,
    pub(super) artifact_superseded_at: Option<i64>,
    artifact_head_inactive: bool,
    edge_valid: bool,
    edge_temporal_fallback: bool,
    pub(super) source_id: String,
    pub(super) source_version_id: String,
    pub(super) source_revision_id: String,
    pub(super) locator: SourceLocator,
    pub(super) hash_digest: String,
    pub(super) source_body: std::sync::Arc<String>,
    pub(super) source_cursor: u64,
    pub(super) source_kind: String,
    pub(super) source_state: String,
    source_superseded: bool,
    pub(super) source_superseded_at: Option<i64>,
    source_head_inactive: bool,
    pub(super) source_valid_from: Option<i64>,
    pub(super) source_valid_until: Option<i64>,
    artifact_properties: Option<PropertyMap>,
}

const MAX_SOURCE_CACHE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone)]
struct CachedSourceArtifact {
    source_body: std::sync::Arc<String>,
    source_state: String,
    source_superseded_at: Option<i64>,
    source_cursor: i64,
    source_kind: String,
    source_valid_from: Option<i64>,
    source_valid_until: Option<i64>,
    source_head_inactive: i64,
    whole_body_sha256: Option<String>,
}

#[derive(Default)]
struct BoundedSourceCache {
    entries: HashMap<(String, String), CachedSourceArtifact>,
    cached_bytes: usize,
}

impl BoundedSourceCache {
    fn get(&self, key: &(String, String)) -> Option<&CachedSourceArtifact> {
        self.entries.get(key)
    }

    fn get_mut(&mut self, key: &(String, String)) -> Option<&mut CachedSourceArtifact> {
        self.entries.get_mut(key)
    }

    fn insert_if_fits(&mut self, key: (String, String), entry: CachedSourceArtifact) {
        let len = entry.source_body.len();
        if self.cached_bytes.saturating_add(len) <= MAX_SOURCE_CACHE_BYTES {
            self.cached_bytes = self.cached_bytes.saturating_add(len);
            self.entries.insert(key, entry);
        }
    }
}

type SourceLinkRow = (String, String, String, String, Option<i64>, Option<i64>, String);
type SourceArtifactRow = (String, String, Option<i64>, i64, String, Option<i64>, Option<i64>, i64);
type NodeArtifactRow =
    (Option<String>, String, String, Option<i64>, Option<i64>, Option<i64>, Option<String>, i64);
type EdgeArtifactRow =
    (Option<String>, String, Option<i64>, Option<i64>, Option<i64>, Option<i64>, Option<String>);

pub(super) fn evidence_as_of_sql_i64(cursor: u64) -> i64 {
    i64::try_from(cursor).unwrap_or(i64::MAX)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_search_result(
    connection: &Connection,
    scope: &crate::scope::ScopePredicate,
    frozen: &FrozenReadContextV1,
    mut search_result: SearchResult,
    include_explanation: bool,
    graph_origins: &std::collections::HashMap<u64, CapturedGraphOrigin>,
    ownership: &[crate::fusion::FusionOwnership],
    contributions: Option<Vec<EvidenceContributionV1>>,
    query_vector_hashes: Option<([u8; 32], [u8; 32])>,
) -> Result<EvidenceSearchResultV1, EngineError> {
    // Evidence must never expose the weaker physical-only proof.
    let physical_sequence =
        search_result.grouping.as_mut().and_then(crate::GroupingDiagnostics::take_sequence_witness);
    let contributions = contributions.ok_or_else(|| {
        EvidenceErrorV1::new(EvidenceErrorReasonV1::EvidenceCorrupt, "/explanation")
    })?;
    if contributions.len() != search_result.results.len()
        || ownership.len() != search_result.results.len()
    {
        return Err(EvidenceErrorV1::new(
            EvidenceErrorReasonV1::EvidenceCorrupt,
            "/explanation/perHit",
        )
        .into());
    }
    if include_explanation {
        let explanation = search_result.explanation.as_ref().ok_or_else(|| {
            EvidenceErrorV1::new(EvidenceErrorReasonV1::EvidenceCorrupt, "/explanation")
        })?;
        if explanation.per_hit.len() != search_result.results.len() {
            return Err(EvidenceErrorV1::new(
                EvidenceErrorReasonV1::EvidenceCorrupt,
                "/explanation/perHit",
            )
            .into());
        }
    }
    let (database_id, key) = frozen_read::page_cursor_material(connection)?;
    let generation = current_generation_id(connection)?;
    let context_bytes = frozen_read::validate_context(&frozen.context)?;
    let database_commitment = keyed(&key, DATABASE_DOMAIN, database_id.as_bytes());
    let context_commitment = keyed(&key, CONTEXT_DOMAIN, &context_bytes);
    let query_vector_binding =
        query_vector_hashes.map(|(vector_hash, profile_mean_hash)| QueryVectorEvidenceBinding {
            request_commitment: keyed(&key, QUERY_VECTOR_REQUEST_DOMAIN, &vector_hash),
            profile_mean_commitment: keyed(&key, PROFILE_MEAN_DOMAIN, &profile_mean_hash),
        });
    let mut witness = physical_sequence.and_then(|physical| {
        super::witness::MintWitness::begin(
            connection,
            frozen,
            scope,
            &key,
            &generation,
            physical,
            ownership,
            &database_commitment,
            &context_commitment,
            query_vector_binding,
        )
        .ok()
    });
    let mut evidence = Vec::with_capacity(search_result.results.len());
    let mut source_cache = BoundedSourceCache::default();
    for (index, (hit, contribution)) in search_result.results.iter().zip(contributions).enumerate()
    {
        if include_explanation
            && search_result
                .explanation
                .as_ref()
                .is_none_or(|exp| exp.per_hit[index].id != hit.write_cursor)
        {
            return Err(EvidenceErrorV1::new(
                EvidenceErrorReasonV1::EvidenceCorrupt,
                "/explanation/perHit",
            )
            .into());
        }
        let artifact_class = match ownership[index] {
            crate::fusion::FusionOwnership::CanonicalNode => EvidenceArtifactClassV1::Node,
            crate::fusion::FusionOwnership::CanonicalEdge => EvidenceArtifactClassV1::Edge,
            crate::fusion::FusionOwnership::OwnerlessNodeFts { .. } => {
                return Err(EvidenceErrorV1::unavailable().into())
            }
        };
        let graph_origin = if hit.branch == SoftFallbackBranch::GraphArm {
            Some(graph_origins.get(&hit.write_cursor).cloned().ok_or_else(|| {
                EvidenceErrorV1::new(
                    EvidenceErrorReasonV1::EvidenceIncomplete,
                    format!("/results/{index}/graphOrigin"),
                )
            })?)
        } else {
            None
        };
        if witness.as_ref().is_some_and(|witness| {
            witness.before_subject(connection, frozen, scope, ownership[index]).is_err()
        }) {
            witness = None;
        }
        let stored = load_stored_with_cache(
            connection,
            scope,
            artifact_class,
            hit.write_cursor,
            frozen.effective_valid_at,
            frozen.context.view.include_out_of_window,
            Some(&mut source_cache),
        )?;
        let graph_edge_commitment = match graph_origin.as_ref() {
            Some(CapturedGraphOrigin::EdgeSeed { edge_cursor })
            | Some(CapturedGraphOrigin::Traversal { edge_cursor, .. }) => {
                let (revision, _, _, _, source_revision) = load_graph_edge_revision(
                    connection,
                    &stored.scope,
                    *edge_cursor,
                    frozen.effective_valid_at,
                    frozen.context.view.include_out_of_window,
                    frozen.context.view.include_superseded,
                )?;
                if !source_revision_is_eligible(
                    connection,
                    &stored.scope,
                    &source_revision,
                    frozen.effective_valid_at,
                    frozen.context.view.include_out_of_window,
                )? {
                    return Err(EvidenceErrorV1::unavailable().into());
                }
                validate_dependency_chain(
                    connection,
                    &stored.scope,
                    &source_revision,
                    &revision,
                    DependencyValidationMode::Persisted,
                )
                .map_err(|_| {
                    EngineError::Evidence(EvidenceErrorV1::new(
                        EvidenceErrorReasonV1::EvidenceCorrupt,
                        format!("/results/{index}/graphOrigin"),
                    ))
                })?;
                Some(keyed(&key, GRAPH_EDGE_DOMAIN, revision.as_bytes()))
            }
            _ => None,
        };
        authorize_intrinsic_lifecycle(connection, &stored, artifact_class, &frozen.context.view)?;
        authorize_source_access(connection, &stored, &frozen.context.eligibility)?;
        if stored.completeness != "complete" {
            return Err(EvidenceErrorV1::new(
                EvidenceErrorReasonV1::EvidenceIncomplete,
                format!("/results/{index}/provenance"),
            )
            .into());
        }
        let verified_sha256 = validate_source_bytes_cached(&stored, Some(&mut source_cache))
            .map_err(|_| {
                EngineError::Evidence(EvidenceErrorV1::new(
                    EvidenceErrorReasonV1::EvidenceCorrupt,
                    format!("/results/{index}/provenance"),
                ))
            })?;
        let verified =
            VerifiedSourceBody { body: &stored.source_body, sha256_hex: &verified_sha256 };
        validate_full_provenance(connection, &stored, &verified_sha256).map_err(|_| {
            EngineError::Evidence(EvidenceErrorV1::new(
                EvidenceErrorReasonV1::EvidenceCorrupt,
                format!("/results/{index}/provenance"),
            ))
        })?;
        load_dependency(connection, &stored.scope, &stored.artifact_revision_id, Some(verified))
            .map_err(|_| {
                EngineError::Evidence(EvidenceErrorV1::new(
                    EvidenceErrorReasonV1::EvidenceCorrupt,
                    format!("/results/{index}/provenance"),
                ))
            })?;
        let locator_bytes = locator_bytes(&stored.locator);
        validate_contribution(&contribution)?;
        let generation_nonce = random_nonce()?;
        let payload = Payload {
            artifact_class,
            write_cursor: hit.write_cursor,
            effective_valid_at: frozen.effective_valid_at,
            database_commitment,
            context_commitment,
            artifact_commitment: keyed(
                &key,
                ARTIFACT_DOMAIN,
                stored.artifact_revision_id.as_bytes(),
            ),
            source_commitment: keyed(&key, SOURCE_DOMAIN, stored.source_revision_id.as_bytes()),
            locator_commitment: keyed(&key, LOCATOR_DOMAIN, &locator_bytes),
            hash_commitment: keyed(&key, HASH_DOMAIN, stored.hash_digest.as_bytes()),
            generation_nonce,
            generation_ciphertext: protect_generation(
                &key,
                &generation_nonce,
                generation.as_str().as_bytes(),
            ),
            arm: EvidenceArmV1::from_branch(hit.branch),
            contribution,
            graph_origin,
            graph_edge_commitment,
            query_vector_binding,
        };
        let token = encode_token(&key, &payload)?;
        if witness.as_mut().is_some_and(|witness| {
            witness
                .subject(
                    connection,
                    frozen,
                    scope,
                    &stored.artifact_revision_id,
                    || {
                        authorize_stored_subject(
                            connection,
                            &stored,
                            payload.artifact_class,
                            payload.write_cursor,
                            frozen,
                        )
                        .map(|_| ())
                    },
                    &payload,
                    &generation,
                    index,
                )
                .is_err()
        }) {
            witness = None;
        }
        evidence.push(EvidenceSidecarEntryV1 {
            schema_version: SCHEMA_VERSION,
            result_index: u32::try_from(index).map_err(|_| EngineError::Storage)?,
            artifact_revision_id: stored.artifact_revision_id,
            evidence_ref: EvidenceRefV1::new(token)?,
        });
    }
    if !include_explanation {
        search_result.explanation = None;
    }
    let proof =
        witness.and_then(|witness| witness.finish(connection, frozen, scope, &generation).ok());
    if let Some(grouping) = search_result.grouping.as_mut() {
        grouping.publish_evidence_witness(proof);
    }
    Ok(EvidenceSearchResultV1 { schema_version: SCHEMA_VERSION, search_result, evidence })
}

pub(crate) fn resolve(
    connection: &Connection,
    request: &EvidenceResolveRequestV1,
    expected_binding: &frozen_read::FrozenReadBinding,
    scope: &crate::scope::ScopePredicate,
) -> Result<ResolvedEvidenceV1, EngineError> {
    if request.schema_version != SCHEMA_VERSION {
        return Err(EvidenceErrorV1::new(
            EvidenceErrorReasonV1::UnsupportedSchemaVersion,
            "/schemaVersion",
        )
        .into());
    }
    let (database_id, key) = frozen_read::page_cursor_material(connection)?;
    let context_bytes = frozen_read::validate_context(&request.context.context)?;
    let database_commitment = keyed(&key, DATABASE_DOMAIN, database_id.as_bytes());
    let context_commitment = keyed(&key, CONTEXT_DOMAIN, &context_bytes);
    let mut profile_mean_cache: Option<Result<[u8; 32], ()>> = None;
    resolve_single_ref(
        connection,
        &key,
        &database_commitment,
        &context_commitment,
        request.evidence_ref.as_str(),
        &request.context,
        expected_binding,
        scope,
        None,
        &mut profile_mean_cache,
    )
}

pub(crate) fn resolve_many_raw(
    connection: &Connection,
    raw_refs: &[&str],
    context: &FrozenReadContextV1,
    expected_binding: &frozen_read::FrozenReadBinding,
    scope: &crate::scope::ScopePredicate,
) -> Result<Vec<EvidenceResolveManyItemV1>, EngineError> {
    let (database_id, key) = frozen_read::page_cursor_material(connection)?;
    let context_bytes = frozen_read::validate_context(&context.context)
        .map_err(|_| EngineError::Evidence(EvidenceErrorV1::unavailable()))?;
    let database_commitment = keyed(&key, DATABASE_DOMAIN, database_id.as_bytes());
    let context_commitment = keyed(&key, CONTEXT_DOMAIN, &context_bytes);

    let mut cache: std::collections::HashMap<
        &str,
        Result<ResolvedEvidenceV1, EvidenceErrorReasonV1>,
    > = std::collections::HashMap::with_capacity(raw_refs.len());
    let mut source_cache = BoundedSourceCache::default();
    let mut profile_mean_cache: Option<Result<[u8; 32], ()>> = None;
    let mut out = Vec::with_capacity(raw_refs.len());

    for (index, &raw_ref) in raw_refs.iter().enumerate() {
        if !cache.contains_key(raw_ref) {
            let outcome = if raw_ref.is_empty() || raw_ref.len() > TOKEN_MAX_BYTES {
                Err(EvidenceErrorReasonV1::EvidenceUnavailable)
            } else {
                match resolve_single_ref(
                    connection,
                    &key,
                    &database_commitment,
                    &context_commitment,
                    raw_ref,
                    context,
                    expected_binding,
                    scope,
                    Some(&mut source_cache),
                    &mut profile_mean_cache,
                ) {
                    Ok(resolved) => Ok(resolved),
                    Err(EngineError::Evidence(error)) => {
                        let reason = match error.reason {
                            EvidenceErrorReasonV1::EvidenceCorrupt => {
                                EvidenceErrorReasonV1::EvidenceCorrupt
                            }
                            EvidenceErrorReasonV1::EvidenceIncomplete => {
                                EvidenceErrorReasonV1::EvidenceIncomplete
                            }
                            _ => EvidenceErrorReasonV1::EvidenceUnavailable,
                        };
                        Err(reason)
                    }
                    Err(other) => return Err(other),
                }
            };
            cache.insert(raw_ref, outcome);
        }
        match cache.get(raw_ref).expect("just inserted") {
            Ok(resolved) => {
                out.push(EvidenceResolveManyItemV1::Resolved(Box::new(resolved.clone())))
            }
            Err(reason) => out.push(EvidenceResolveManyItemV1::Refused(EvidenceErrorV1::new(
                *reason,
                format!("/evidenceRefs/{index}"),
            ))),
        }
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn resolve_single_ref(
    connection: &Connection,
    key: &[u8],
    database_commitment: &[u8; 32],
    context_commitment: &[u8; 32],
    raw_ref: &str,
    context: &FrozenReadContextV1,
    expected_binding: &frozen_read::FrozenReadBinding,
    scope: &crate::scope::ScopePredicate,
    mut source_cache: Option<&mut BoundedSourceCache>,
    profile_mean_cache: &mut Option<Result<[u8; 32], ()>>,
) -> Result<ResolvedEvidenceV1, EngineError> {
    let payload = decode_token(key, raw_ref)?;
    if payload.database_commitment != *database_commitment
        || payload.context_commitment != *context_commitment
        || payload.effective_valid_at != context.effective_valid_at
    {
        return Err(EvidenceErrorV1::unavailable().into());
    }
    if let Some(binding) = payload.query_vector_binding {
        let cached = match *profile_mean_cache {
            Some(result) => result,
            None => {
                let computed = crate::query_vector::validate_snapshot_default_profile(connection)
                    .map(|validated| validated.profile_mean_hash)
                    .map_err(|_| ());
                *profile_mean_cache = Some(computed);
                computed
            }
        };
        let Ok(profile_mean_hash) = cached else {
            return Err(EvidenceErrorV1::unavailable().into());
        };
        let expected_commitment = keyed(key, PROFILE_MEAN_DOMAIN, &profile_mean_hash);
        if !frozen_read::constant_time_eq(&binding.profile_mean_commitment, &expected_commitment) {
            return Err(EvidenceErrorV1::unavailable().into());
        }
    }
    if payload.artifact_class == EvidenceArtifactClassV1::Edge
        || payload.arm == EvidenceArmV1::GraphArm
    {
        super::authority::checkpoint(
            connection,
            context,
            expected_binding,
            scope,
            frozen_read::ReadSurface::EvidenceGraph,
        )?;
    }
    let stored = load_stored_with_cache(
        connection,
        scope,
        payload.artifact_class,
        payload.write_cursor,
        payload.effective_valid_at,
        context.context.view.include_out_of_window,
        source_cache.as_deref_mut(),
    )
    .map_err(|_| EngineError::Evidence(EvidenceErrorV1::unavailable()))?;
    if payload.artifact_commitment
        != keyed(key, ARTIFACT_DOMAIN, stored.artifact_revision_id.as_bytes())
        || payload.source_commitment
            != keyed(key, SOURCE_DOMAIN, stored.source_revision_id.as_bytes())
        || payload.locator_commitment != keyed(key, LOCATOR_DOMAIN, &locator_bytes(&stored.locator))
        || payload.hash_commitment != keyed(key, HASH_DOMAIN, stored.hash_digest.as_bytes())
    {
        return Err(EvidenceErrorV1::unavailable().into());
    }
    let (graph_origin, graph_provenance) =
        match (&payload.graph_origin, payload.graph_edge_commitment) {
            (None, None) if payload.arm != EvidenceArmV1::GraphArm => (None, None),
            (Some(CapturedGraphOrigin::EdgeSeed { edge_cursor }), Some(commitment))
                if payload.arm == EvidenceArmV1::GraphArm =>
            {
                let (revision, from_id, to_id, _, source_revision_id) = load_graph_edge_revision(
                    connection,
                    &stored.scope,
                    *edge_cursor,
                    payload.effective_valid_at,
                    context.context.view.include_out_of_window,
                    context.context.view.include_superseded,
                )
                .map_err(|_| EngineError::Evidence(EvidenceErrorV1::unavailable()))?;
                if commitment != keyed(key, GRAPH_EDGE_DOMAIN, revision.as_bytes())
                    || stored
                        .logical_id
                        .as_ref()
                        .is_none_or(|logical| logical != &from_id && logical != &to_id)
                    || !source_revision_is_eligible(
                        connection,
                        &stored.scope,
                        &source_revision_id,
                        payload.effective_valid_at,
                        context.context.view.include_out_of_window,
                    )?
                {
                    return Err(EvidenceErrorV1::unavailable().into());
                }
                (
                    Some(EvidenceGraphOriginV1::EdgeSeed {
                        edge_artifact_revision_id: revision.clone(),
                        seed_source: GraphArmSeedSource::EdgeFts,
                    }),
                    Some((revision, source_revision_id)),
                )
            }
            (
                Some(CapturedGraphOrigin::Traversal { edge_cursor, hop_count, seed_source }),
                Some(commitment),
            ) if payload.arm == EvidenceArmV1::GraphArm => {
                let (revision, from_id, to_id, _, source_revision_id) = load_graph_edge_revision(
                    connection,
                    &stored.scope,
                    *edge_cursor,
                    payload.effective_valid_at,
                    context.context.view.include_out_of_window,
                    context.context.view.include_superseded,
                )
                .map_err(|_| EngineError::Evidence(EvidenceErrorV1::unavailable()))?;
                if commitment != keyed(key, GRAPH_EDGE_DOMAIN, revision.as_bytes())
                    || stored
                        .logical_id
                        .as_ref()
                        .is_none_or(|logical| logical != &from_id && logical != &to_id)
                    || !source_revision_is_eligible(
                        connection,
                        &stored.scope,
                        &source_revision_id,
                        payload.effective_valid_at,
                        context.context.view.include_out_of_window,
                    )?
                {
                    return Err(EvidenceErrorV1::unavailable().into());
                }
                (
                    Some(EvidenceGraphOriginV1::Traversal {
                        edge_artifact_revision_id: revision.clone(),
                        hop_count: *hop_count,
                        seed_source: *seed_source,
                    }),
                    Some((revision, source_revision_id)),
                )
            }
            _ => return Err(EvidenceErrorV1::unavailable().into()),
        };
    let (source_state, artifact_lifecycle) = authorize_stored_subject(
        connection,
        &stored,
        payload.artifact_class,
        payload.write_cursor,
        context,
    )?;
    if stored.completeness != "complete" {
        return Err(
            EvidenceErrorV1::new(EvidenceErrorReasonV1::EvidenceIncomplete, "/provenance").into()
        );
    }
    let canonical_source_hash =
        CanonicalHash::sha256(stored.hash_digest.clone()).map_err(|_| {
            EvidenceErrorV1::new(EvidenceErrorReasonV1::EvidenceCorrupt, "/canonicalSourceHash")
        })?;
    let actual_hash = validate_source_bytes_cached(&stored, source_cache)?;
    let evidence_text = slice(&stored.source_body, &stored.locator)?;
    let verified = VerifiedSourceBody { body: &stored.source_body, sha256_hex: &actual_hash };
    validate_full_provenance(connection, &stored, &actual_hash)?;
    if let Some((edge_revision, source_revision)) = graph_provenance {
        validate_dependency_chain_with_verified_hash(
            connection,
            &stored.scope,
            &source_revision,
            &edge_revision,
            DependencyValidationMode::Persisted,
            Some(verified),
        )
        .map_err(|_| {
            EngineError::Evidence(EvidenceErrorV1::new(
                EvidenceErrorReasonV1::EvidenceCorrupt,
                "/projectionOrigin/graphOrigin",
            ))
        })?;
    }
    let generation = resolve_generation(
        connection,
        key,
        &payload.generation_nonce,
        &payload.generation_ciphertext,
    )?;
    let dependency =
        load_dependency(connection, &stored.scope, &stored.artifact_revision_id, Some(verified))?;
    Ok(ResolvedEvidenceV1 {
        schema_version: SCHEMA_VERSION,
        logical_id: stored.logical_id,
        artifact_revision_id: stored.artifact_revision_id,
        source_id: stored.source_id,
        source_version_id: stored.source_version_id,
        source_revision_id: stored.source_revision_id,
        locator: stored.locator,
        canonical_source_body: std::sync::Arc::unwrap_or_clone(stored.source_body),
        evidence_text,
        canonical_source_hash,
        effective_valid_at: payload.effective_valid_at,
        artifact_lifecycle,
        source_lifecycle_state: source_state,
        projection_origin: EvidenceProjectionOriginV1 {
            schema_version: SCHEMA_VERSION,
            artifact_class: payload.artifact_class,
            representative_arm: payload.arm,
            projection_generation_id: generation,
            graph_origin,
        },
        retrieval_contribution: payload.contribution,
        dependency,
        properties: stored.artifact_properties,
    })
}

pub(super) fn authorize_stored_subject(
    connection: &Connection,
    stored: &StoredEvidence,
    class: EvidenceArtifactClassV1,
    cursor: u64,
    context: &FrozenReadContextV1,
) -> Result<(LifecycleState, EvidenceArtifactLifecycleV1), EngineError> {
    let state = authorize_intrinsic_lifecycle(connection, stored, class, &context.context.view)?;
    let eligibility = &context.context.eligibility;
    let artifact_eligible = match class {
        EvidenceArtifactClassV1::Node => text_hit_passes_filter_view(
            connection,
            cursor,
            &stored.artifact_kind,
            Some(eligibility),
            &context.context.view,
        ),
        EvidenceArtifactClassV1::Edge => {
            edge_fts_hit_passes_filter(connection, cursor, &stored.artifact_kind, Some(eligibility))
        }
    }
    .map_err(|_| EngineError::Storage)?;
    if !artifact_eligible {
        return Err(EvidenceErrorV1::unavailable().into());
    }
    authorize_source_access(connection, stored, eligibility)?;
    Ok(state)
}

fn authorize_source_access(
    connection: &Connection,
    stored: &StoredEvidence,
    eligibility: &SearchFilter,
) -> Result<(), EngineError> {
    // A source is a separately authorized canonical artifact. Artifact-scoped
    // selectors (kind, source_type, property_predicates) select the returned
    // artifact, while access-bearing attributes, metadata, lifecycle, and
    // scope constrain both artifact and canonical source bytes (ADR-0.8.32 #103).
    let mut source_filter = eligibility.clone();
    source_filter.kind = None;
    source_filter.source_type = None;
    source_filter.property_predicates.clear();
    if !text_hit_passes_filter(
        connection,
        stored.source_cursor,
        &stored.source_kind,
        Some(&source_filter),
    )
    .map_err(|_| EngineError::Storage)?
    {
        return Err(EvidenceErrorV1::unavailable().into());
    }
    Ok(())
}

fn authorize_intrinsic_lifecycle(
    connection: &Connection,
    stored: &StoredEvidence,
    artifact_class: EvidenceArtifactClassV1,
    view: &ReadView,
) -> Result<(LifecycleState, EvidenceArtifactLifecycleV1), EngineError> {
    if (stored.artifact_superseded && !view.include_superseded)
        || stored.source_superseded
        || active_barrier_for_source(connection, &stored.scope, &stored.source_revision_id)?
    {
        return Err(EvidenceErrorV1::unavailable().into());
    }
    let source_state = LifecycleState::from_str_opt(&stored.source_state)
        .filter(|state| *state == LifecycleState::Active)
        .ok_or_else(EvidenceErrorV1::unavailable)?;
    let artifact_lifecycle = match artifact_class {
        EvidenceArtifactClassV1::Node => {
            let state = stored
                .artifact_state
                .as_deref()
                .and_then(LifecycleState::from_str_opt)
                .filter(|state| view.include_inactive || *state == LifecycleState::Active)
                .ok_or_else(EvidenceErrorV1::unavailable)?;
            EvidenceArtifactLifecycleV1::Node { state, superseded: stored.artifact_superseded }
        }
        EvidenceArtifactClassV1::Edge => {
            if !stored.edge_valid {
                return Err(EvidenceErrorV1::unavailable().into());
            }
            EvidenceArtifactLifecycleV1::Edge {
                superseded: stored.artifact_superseded,
                valid_at_effective: true,
            }
        }
    };
    Ok((source_state, artifact_lifecycle))
}

pub(super) fn authorize_graph_intrinsic_lifecycle(
    connection: &Connection,
    stored: &StoredEvidence,
    artifact_class: EvidenceArtifactClassV1,
    view: &ReadView,
    historical: bool,
) -> Result<(), EngineError> {
    if !historical {
        authorize_intrinsic_lifecycle(connection, stored, artifact_class, view)?;
        if artifact_class == EvidenceArtifactClassV1::Edge && stored.edge_temporal_fallback {
            return Err(EvidenceErrorV1::unavailable().into());
        }
        return Ok(());
    }
    if stored.artifact_head_inactive
        || stored.source_head_inactive
        || active_barrier_for_source(connection, &stored.scope, &stored.source_revision_id)?
    {
        return Err(EvidenceErrorV1::unavailable().into());
    }
    LifecycleState::from_str_opt(&stored.source_state)
        .filter(|state| *state == LifecycleState::Active)
        .ok_or_else(EvidenceErrorV1::unavailable)?;
    match artifact_class {
        EvidenceArtifactClassV1::Node => {
            stored
                .artifact_state
                .as_deref()
                .and_then(LifecycleState::from_str_opt)
                .filter(|state| *state == LifecycleState::Active)
                .ok_or_else(EvidenceErrorV1::unavailable)?;
        }
        EvidenceArtifactClassV1::Edge => {
            if !stored.edge_valid || stored.edge_temporal_fallback {
                return Err(EvidenceErrorV1::unavailable().into());
            }
        }
    }
    Ok(())
}

fn validate_contribution(contribution: &EvidenceContributionV1) -> Result<(), EngineError> {
    let values = [
        Some(contribution.fused_score),
        contribution.ce_score,
        Some(contribution.blended_score),
        contribution.importance,
        contribution.confidence,
    ];
    if values.into_iter().flatten().any(|value| !value.is_finite()) {
        return Err(EvidenceErrorV1::new(
            EvidenceErrorReasonV1::EvidenceCorrupt,
            "/explanation/perHit",
        )
        .into());
    }
    Ok(())
}

pub(super) fn load_stored(
    connection: &Connection,
    scope: &crate::scope::ScopePredicate,
    class: EvidenceArtifactClassV1,
    cursor: u64,
    effective: i64,
    include_out_of_window: bool,
) -> Result<StoredEvidence, EngineError> {
    load_stored_with_cache(connection, scope, class, cursor, effective, include_out_of_window, None)
}

fn load_stored_with_cache(
    connection: &Connection,
    scope: &crate::scope::ScopePredicate,
    class: EvidenceArtifactClassV1,
    cursor: u64,
    effective: i64,
    include_out_of_window: bool,
    source_cache: Option<&mut BoundedSourceCache>,
) -> Result<StoredEvidence, EngineError> {
    let cursor = i64::try_from(cursor).map_err(|_| EvidenceErrorV1::unavailable())?;
    let mut binds = vec![
        rusqlite::types::Value::Text(class.as_str().to_string()),
        rusqlite::types::Value::Integer(cursor),
    ];
    let mut scope_sql = String::new();
    scope.append_sql_values("scope", &mut scope_sql, &mut binds);
    let artifact_sql = format!(
        "SELECT revision_id,completeness,scope FROM _fathomdb_artifact_revisions \
         WHERE artifact_class=?1 AND write_cursor=?2 AND ({scope_sql})"
    );
    let artifact: Option<(String, String, String)> = connection
        .prepare_cached(&artifact_sql)
        .and_then(|mut stmt| {
            stmt.query_row(rusqlite::params_from_iter(binds.iter()), |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .optional()
        })
        .map_err(|_| EngineError::Storage)?;
    let (artifact_revision_id, completeness, row_scope) =
        artifact.ok_or_else(EvidenceErrorV1::unavailable)?;
    let link: Option<SourceLinkRow> = connection
        .prepare_cached(
            "SELECT source_id,source_version_id,source_revision_id,locator_kind,\
                    start_byte,end_byte,hash_digest FROM _fathomdb_source_links \
             WHERE scope=?1 AND artifact_revision_id=?2",
        )
        .and_then(|mut stmt| {
            stmt.query_row(rusqlite::params![&row_scope, &artifact_revision_id], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                ))
            })
            .optional()
        })
        .map_err(|_| EngineError::Storage)?;
    let (source_id, source_version_id, source_revision_id, locator_kind, start, end, hash_digest) =
        link.ok_or_else(|| {
            EvidenceErrorV1::new(EvidenceErrorReasonV1::EvidenceIncomplete, "/provenance")
        })?;
    let locator = match (locator_kind.as_str(), start, end) {
        ("whole_body", None, None) => SourceLocator::WholeBody,
        ("utf8_bytes", Some(start), Some(end)) if start >= 0 && end >= 0 => {
            SourceLocator::utf8_bytes(start as u64, end as u64)
        }
        _ => {
            return Err(EvidenceErrorV1::new(
                EvidenceErrorReasonV1::EvidenceCorrupt,
                "/provenance/sourceLocator",
            )
            .into())
        }
    };
    let cached_source = if let Some(cache) = source_cache {
        let key = (row_scope.clone(), source_revision_id.clone());
        if let Some(entry) = cache.get(&key) {
            entry.clone()
        } else {
            let row =
                load_canonical_source_artifact_row(connection, &row_scope, &source_revision_id)?;
            let entry = CachedSourceArtifact {
                source_body: std::sync::Arc::new(row.0),
                source_state: row.1,
                source_superseded_at: row.2,
                source_cursor: row.3,
                source_kind: row.4,
                source_valid_from: row.5,
                source_valid_until: row.6,
                source_head_inactive: row.7,
                whole_body_sha256: None,
            };
            cache.insert_if_fits(key, entry.clone());
            entry
        }
    } else {
        let row = load_canonical_source_artifact_row(connection, &row_scope, &source_revision_id)?;
        CachedSourceArtifact {
            source_body: std::sync::Arc::new(row.0),
            source_state: row.1,
            source_superseded_at: row.2,
            source_cursor: row.3,
            source_kind: row.4,
            source_valid_from: row.5,
            source_valid_until: row.6,
            source_head_inactive: row.7,
            whole_body_sha256: None,
        }
    };
    let CachedSourceArtifact {
        source_body,
        source_state,
        source_superseded_at,
        source_cursor,
        source_kind,
        source_valid_from,
        source_valid_until,
        source_head_inactive,
        ..
    } = cached_source;
    if !include_out_of_window
        && (source_valid_from.is_some_and(|start| start > effective)
            || source_valid_until.is_some_and(|end| end <= effective))
    {
        return Err(EvidenceErrorV1::unavailable().into());
    }
    let (
        logical_id,
        artifact_kind,
        artifact_state,
        artifact_superseded_at,
        artifact_head_inactive,
        _artifact_valid_from,
        _artifact_valid_until,
        edge_valid,
        edge_temporal_fallback,
        artifact_properties_raw,
    ) = match class {
        EvidenceArtifactClassV1::Node => {
            let row: Option<NodeArtifactRow> = connection
                .query_row(
                    "SELECT logical_id,kind,state,superseded_at,valid_from,valid_until,properties,\
                            CASE WHEN superseded_at IS NOT NULL AND logical_id IS NOT NULL \
                                 AND EXISTS(SELECT 1 FROM canonical_nodes cur \
                                            WHERE cur.scope=canonical_nodes.scope \
                                              AND cur.logical_id=canonical_nodes.logical_id \
                                              AND cur.superseded_at IS NULL \
                                              AND cur.state!='active') \
                                 THEN 1 ELSE 0 END \
                         FROM canonical_nodes WHERE scope=?1 AND write_cursor=?2",
                    rusqlite::params![&row_scope, cursor],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            row.get(5)?,
                            row.get(6)?,
                            row.get(7)?,
                        ))
                    },
                )
                .optional()
                .map_err(|_| EngineError::Storage)?;
            let (
                logical,
                kind,
                state,
                superseded,
                valid_from,
                valid_until,
                props_raw,
                head_inactive,
            ) = row.ok_or_else(EvidenceErrorV1::unavailable)?;
            let valid = valid_from.is_none_or(|start| start <= effective)
                && valid_until.is_none_or(|end| end > effective);
            if !include_out_of_window && !valid {
                return Err(EvidenceErrorV1::unavailable().into());
            }
            (
                logical,
                kind,
                Some(state),
                superseded,
                head_inactive != 0,
                valid_from,
                valid_until,
                true,
                false,
                props_raw,
            )
        }
        EvidenceArtifactClassV1::Edge => {
            let row: Option<EdgeArtifactRow> = connection
                .query_row(
                    "SELECT logical_id,kind,superseded_at,t_valid,t_invalid,temporal_fallback,properties \
                     FROM canonical_edges WHERE scope=?1 AND write_cursor=?2",
                    rusqlite::params![&row_scope, cursor],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            row.get(5)?,
                            row.get(6)?,
                        ))
                    },
                )
                .optional()
                .map_err(|_| EngineError::Storage)?;
            let (logical, kind, superseded, valid_from, valid_until, temporal_fallback, props_raw) =
                row.ok_or_else(EvidenceErrorV1::unavailable)?;
            let valid = include_out_of_window
                || (valid_from.is_none_or(|start| start <= effective)
                    && valid_until.is_none_or(|end| end > effective));
            (
                logical,
                kind,
                None,
                superseded,
                false,
                valid_from,
                valid_until,
                valid,
                temporal_fallback.unwrap_or(0) != 0,
                props_raw,
            )
        }
    };
    let artifact_properties = decode_properties_json(artifact_properties_raw.as_deref())?;
    Ok(StoredEvidence {
        scope: row_scope,
        artifact_revision_id,
        completeness,
        logical_id,
        artifact_kind,
        artifact_state,
        artifact_superseded: artifact_superseded_at.is_some(),
        artifact_superseded_at,
        artifact_head_inactive,
        edge_valid,
        edge_temporal_fallback,
        source_id,
        source_version_id,
        source_revision_id,
        locator,
        hash_digest,
        source_body,
        source_cursor: u64::try_from(source_cursor).map_err(|_| EngineError::Storage)?,
        source_kind,
        source_state,
        source_superseded: source_superseded_at.is_some(),
        source_superseded_at,
        source_head_inactive: source_head_inactive != 0,
        source_valid_from,
        source_valid_until,
        artifact_properties,
    })
}

fn load_graph_edge_revision(
    connection: &Connection,
    scope: &str,
    cursor: u64,
    effective: i64,
    include_out_of_window: bool,
    include_superseded: bool,
) -> Result<(String, String, String, String, String), EngineError> {
    let cursor = i64::try_from(cursor).map_err(|_| EvidenceErrorV1::unavailable())?;
    connection
        .query_row(
            "SELECT ar.revision_id,e.from_id,e.to_id,e.kind,l.source_revision_id \
             FROM canonical_edges e \
             JOIN _fathomdb_artifact_revisions ar \
               ON ar.scope=e.scope AND ar.write_cursor=e.write_cursor AND ar.artifact_class='edge' \
             JOIN _fathomdb_source_links l \
               ON l.scope=ar.scope AND l.artifact_revision_id=ar.revision_id \
             WHERE e.scope=?1 AND e.write_cursor=?2 AND (?5=1 OR e.superseded_at IS NULL) \
               AND (?4=1 OR ((e.t_valid IS NULL OR e.t_valid<=?3) \
                             AND (e.t_invalid IS NULL OR e.t_invalid>?3))) \
               AND (e.temporal_fallback IS NULL OR e.temporal_fallback=0)",
            rusqlite::params![
                scope,
                cursor,
                effective,
                i64::from(include_out_of_window),
                i64::from(include_superseded)
            ],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        )
        .optional()
        .map_err(|_| EngineError::Storage)?
        .ok_or_else(|| EvidenceErrorV1::unavailable().into())
}

fn source_revision_is_eligible(
    connection: &Connection,
    scope: &str,
    source_revision_id: &str,
    effective: i64,
    include_out_of_window: bool,
) -> Result<bool, EngineError> {
    if active_barrier_for_source(connection, scope, source_revision_id)? {
        return Ok(false);
    }
    connection
        .query_row(
            "SELECT EXISTS(\
               SELECT 1 FROM _fathomdb_artifact_revisions ar \
               JOIN canonical_nodes n ON n.scope=ar.scope AND n.write_cursor=ar.write_cursor \
               WHERE ar.scope=?1 AND ar.revision_id=?2 AND ar.artifact_class='node' \
                 AND ar.artifact_role='canonical_source' AND ar.completeness='complete' \
                 AND n.superseded_at IS NULL AND n.state='active' \
                 AND (?4=1 OR ((n.valid_from IS NULL OR n.valid_from<=?3) \
                               AND (n.valid_until IS NULL OR n.valid_until>?3)))\
             )",
            rusqlite::params![
                scope,
                source_revision_id,
                effective,
                i64::from(include_out_of_window)
            ],
            |row| row.get(0),
        )
        .map_err(|_| EngineError::Storage)
}

fn resolve_generation(
    connection: &Connection,
    key: &[u8],
    nonce: &[u8; 16],
    ciphertext: &[u8],
) -> Result<ProjectionGenerationId, EngineError> {
    let plaintext = protect_generation(key, nonce, ciphertext);
    let generation = String::from_utf8(plaintext).map_err(|_| EvidenceErrorV1::unavailable())?;
    let generation = ProjectionGenerationId::new(generation)
        .map_err(|_| EngineError::Evidence(EvidenceErrorV1::unavailable()))?;
    let exists: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM _fathomdb_projection_generations \
             WHERE generation_id=?1)",
            [generation.as_str()],
            |row| row.get(0),
        )
        .map_err(|_| EngineError::Storage)?;
    if !exists {
        return Err(EvidenceErrorV1::unavailable().into());
    }
    Ok(generation)
}

pub(super) fn validate_source_bytes(stored: &StoredEvidence) -> Result<String, EngineError> {
    validate_source_bytes_cached(stored, None)
}

#[cfg(test)]
fn source_loader_counter_map() -> &'static std::sync::Mutex<HashMap<String, usize>> {
    static MAP: std::sync::OnceLock<std::sync::Mutex<HashMap<String, usize>>> =
        std::sync::OnceLock::new();
    MAP.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

#[cfg(test)]
fn record_source_loader_entry_for_test(source_revision_id: &str) {
    if let Ok(mut map) = source_loader_counter_map().lock() {
        *map.entry(source_revision_id.to_owned()).or_insert(0) += 1;
    }
}

#[cfg(test)]
pub(crate) fn reset_source_loader_entries_for_test(source_revision_id: &str) {
    if let Ok(mut map) = source_loader_counter_map().lock() {
        map.remove(source_revision_id);
    }
}

#[cfg(test)]
pub(crate) fn source_loader_entries_for_test(source_revision_id: &str) -> usize {
    source_loader_counter_map()
        .lock()
        .ok()
        .and_then(|map| map.get(source_revision_id).copied())
        .unwrap_or(0)
}

fn load_canonical_source_artifact_row(
    connection: &Connection,
    row_scope: &str,
    source_revision_id: &str,
) -> Result<SourceArtifactRow, EngineError> {
    #[cfg(test)]
    record_source_loader_entry_for_test(source_revision_id);
    let source: Option<SourceArtifactRow> = connection
        .prepare_cached(
            "SELECT n.body,n.state,n.superseded_at,n.write_cursor,n.kind,n.valid_from,n.valid_until,\
                    CASE WHEN n.superseded_at IS NOT NULL AND n.logical_id IS NOT NULL \
                         AND EXISTS(SELECT 1 FROM canonical_nodes cur \
                                    WHERE cur.scope=n.scope \
                                      AND cur.logical_id=n.logical_id \
                                      AND cur.superseded_at IS NULL \
                                      AND cur.state!='active') \
                         THEN 1 ELSE 0 END \
             FROM _fathomdb_artifact_revisions ar \
             JOIN canonical_nodes n ON n.scope=ar.scope AND n.write_cursor=ar.write_cursor \
             WHERE ar.scope=?1 AND ar.revision_id=?2 AND ar.artifact_class='node' \
               AND ar.artifact_role='canonical_source'",
        )
        .and_then(|mut stmt| {
            stmt.query_row(rusqlite::params![row_scope, source_revision_id], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                ))
            })
            .optional()
        })
        .map_err(|_| EngineError::Storage)?;
    source.ok_or_else(|| EvidenceErrorV1::unavailable().into())
}

fn validate_source_bytes_cached(
    stored: &StoredEvidence,
    source_cache: Option<&mut BoundedSourceCache>,
) -> Result<String, EngineError> {
    CanonicalHash::sha256(stored.hash_digest.clone()).map_err(|_| {
        EvidenceErrorV1::new(EvidenceErrorReasonV1::EvidenceCorrupt, "/canonicalSourceHash")
    })?;
    let actual_hash = if let Some(cache) = source_cache {
        let key = (stored.scope.clone(), stored.source_revision_id.clone());
        if let Some(entry) = cache.get_mut(&key) {
            if let Some(cached_hash) = &entry.whole_body_sha256 {
                cached_hash.clone()
            } else {
                let computed = canonical_body_hash(&stored.source_body);
                entry.whole_body_sha256 = Some(computed.clone());
                computed
            }
        } else {
            canonical_body_hash(&stored.source_body)
        }
    } else {
        canonical_body_hash(&stored.source_body)
    };
    if actual_hash != stored.hash_digest {
        return Err(EvidenceErrorV1::new(
            EvidenceErrorReasonV1::EvidenceCorrupt,
            "/canonicalSourceHash",
        )
        .into());
    }
    slice(&stored.source_body, &stored.locator)?;
    Ok(actual_hash)
}

pub(super) fn validate_full_provenance(
    connection: &Connection,
    stored: &StoredEvidence,
    verified_sha256: &str,
) -> Result<(), EngineError> {
    let verified =
        Some(VerifiedSourceBody { body: &stored.source_body, sha256_hex: verified_sha256 });
    let validation = if stored.artifact_revision_id == stored.source_revision_id {
        load_persisted_canonical_source_with_verified_hash(
            connection,
            &stored.scope,
            &stored.source_revision_id,
            verified,
        )
        .and_then(|source| source.ok_or(EngineError::Storage).map(|_| ()))
    } else {
        validate_dependency_chain_with_verified_hash(
            connection,
            &stored.scope,
            &stored.source_revision_id,
            &stored.artifact_revision_id,
            DependencyValidationMode::Persisted,
            verified,
        )
    };
    validation.map_err(|_| {
        EngineError::Evidence(EvidenceErrorV1::new(
            EvidenceErrorReasonV1::EvidenceCorrupt,
            "/provenance",
        ))
    })
}

pub(super) fn load_dependency(
    connection: &Connection,
    scope: &str,
    artifact_revision_id: &str,
    verified: Option<VerifiedSourceBody<'_>>,
) -> Result<Option<SourceDependencyV1>, EngineError> {
    let row: Option<(i64, String, i64, String)> = connection
        .prepare_cached(
            "SELECT d.schema_version,d.dependency_id,d.registered_dependency_generation,\
                    l.source_revision_id \
             FROM _fathomdb_source_dependencies d \
             LEFT JOIN _fathomdb_source_links l \
               ON l.scope=d.scope AND l.artifact_revision_id=d.derived_revision_id \
             WHERE d.scope=?1 AND d.derived_revision_id=?2",
        )
        .and_then(|mut stmt| {
            stmt.query_row(rusqlite::params![scope, artifact_revision_id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .optional()
        })
        .map_err(|_| EngineError::Storage)?;
    let Some((schema, dependency_id, generation, source_revision_id)) = row else {
        return Ok(None);
    };
    validate_persisted_dependency_row(
        connection,
        schema,
        &dependency_id,
        artifact_revision_id,
        generation,
    )
    .map_err(|_| {
        EngineError::Evidence(EvidenceErrorV1::new(
            EvidenceErrorReasonV1::EvidenceCorrupt,
            "/dependency",
        ))
    })?;
    validate_dependency_chain_with_verified_hash(
        connection,
        scope,
        &source_revision_id,
        artifact_revision_id,
        DependencyValidationMode::Persisted,
        verified,
    )
    .map_err(|_| {
        EngineError::Evidence(EvidenceErrorV1::new(
            EvidenceErrorReasonV1::EvidenceCorrupt,
            "/dependency",
        ))
    })?;
    Ok(Some(SourceDependencyV1 {
        schema_version: 1,
        dependency_id: DependencyId(dependency_id),
        source_revision_id: SourceRevisionId(source_revision_id),
        derived_revision_id: ArtifactRevisionId(artifact_revision_id.to_string()),
        registered_dependency_generation: u64::try_from(generation)
            .map_err(|_| EngineError::Storage)?,
    }))
}
