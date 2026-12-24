use rusqlite::Connection;

use crate::errors::EngineError;
use crate::frozen_read::{self, FrozenReadError, FrozenReadErrorReason, GraphSnapshotWatermarks};
use crate::pagination::{PageError, PageErrorReason};
use crate::scope::ScopePredicate;
use crate::temporal::ReadView;

use super::types::{
    GraphExpandRequestV1, GraphExpansionErrorReasonV1, GraphExpansionErrorV1, GraphReadContextV1,
    TraversalDirection,
};

pub(crate) const GRAPH_CURSOR_PREFIX: &str = "fdbgc1";
pub(crate) const GRAPH_CURSOR_MAX_BYTES: usize = 2 * 1024;
const CURSOR_SCHEMA_VERSION: u32 = 1;
const ORDERING_VERSION: u32 = 1;

const GRAPH_CURSOR_MAC_DOMAIN: &[u8] = b"fathomdb.graph-cursor.v1\0";
const GRAPH_CURSOR_STREAM_DOMAIN: &[u8] = b"fathomdb.graph-cursor.stream.v1\0";
const GRAPH_CURSOR_REQ_DOMAIN: &[u8] = b"fathomdb.graph-cursor-req.v1\0";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum GraphCursorOp {
    GraphExpand = 1,
    GraphNeighbors = 2,
}

impl GraphCursorOp {
    fn tag(self) -> u8 {
        self as u8
    }

    fn from_tag(tag: u8) -> Option<Self> {
        match tag {
            1 => Some(Self::GraphExpand),
            2 => Some(Self::GraphNeighbors),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum GraphSnapshotBinding {
    FrozenTokenDigest([u8; 32]),
    CurrentWatermarks(GraphSnapshotWatermarks),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct GraphNeighborsKeyset {
    pub(super) min_depth: u32,
    pub(super) last_logical_id: String,
    pub(super) last_scope_index: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct GraphExpandKeyset {
    pub(super) hop_count: u32,
    pub(super) seed_ordinal: u32,
    pub(super) predecessor_logical_id: String,
    pub(super) terminal_direction: u8,
    pub(super) terminal_edge_kind: String,
    pub(super) target_logical_id: String,
    pub(super) target_scope_index: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum GraphCursorKeyset {
    Expand(GraphExpandKeyset),
    Neighbors(GraphNeighborsKeyset),
}

impl GraphCursorKeyset {
    fn scope_index(&self) -> u32 {
        match self {
            Self::Expand(k) => k.target_scope_index,
            Self::Neighbors(k) => k.last_scope_index,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct GraphCursorPayload {
    pub(super) database_id: String,
    pub(super) operation: GraphCursorOp,
    pub(super) request_digest: [u8; 32],
    pub(super) effective_valid_at: i64,
    pub(super) snapshot_binding: GraphSnapshotBinding,
    pub(super) scope_digest: Option<[u8; 32]>,
    pub(super) ordering_version: u32,
    pub(super) page_limit: u32,
    pub(super) keyset: GraphCursorKeyset,
}

pub(super) enum ExpectedSnapshotBinding {
    Frozen([u8; 32]),
    Current { include_query_seed_state: bool },
}

pub(super) fn scope_index_for(scope: &ScopePredicate, target_scope: &str) -> Option<u32> {
    scope
        .read_scopes()
        .binary_search_by(|s| s.as_str().cmp(target_scope))
        .ok()
        .and_then(|idx| u32::try_from(idx).ok())
}

pub(super) fn neighbors_request_digest(
    root_logical_id: &str,
    depth: u32,
    direction: TraversalDirection,
    view: &ReadView,
) -> [u8; 32] {
    let mut bytes = Vec::new();
    bytes.push(GraphCursorOp::GraphNeighbors.tag());
    frozen_read::encode_string(&mut bytes, root_logical_id);
    frozen_read::encode_u32(&mut bytes, depth);
    bytes.push(direction_tag(direction));
    bytes.push(u8::from(view.include_superseded));
    bytes.push(u8::from(view.include_inactive));
    bytes.push(u8::from(view.include_out_of_window));
    match view.valid_as_of {
        None => bytes.push(0),
        Some(ts) => {
            bytes.push(1);
            frozen_read::encode_i64(&mut bytes, ts);
        }
    }
    frozen_read::digest(GRAPH_CURSOR_REQ_DOMAIN, &bytes)
}

pub(super) fn expand_request_digest(
    request: &GraphExpandRequestV1,
    canonical_request_without_cursor: &[u8],
) -> [u8; 32] {
    let mut bytes = Vec::new();
    bytes.push(GraphCursorOp::GraphExpand.tag());
    let (mode_tag, read_context) = match &request.context {
        GraphReadContextV1::Current { context, .. } => (0u8, context),
        GraphReadContextV1::Frozen { context, .. } => (1u8, &context.context),
    };
    bytes.push(mode_tag);
    frozen_read::encode_u32(
        &mut bytes,
        u32::try_from(canonical_request_without_cursor.len()).unwrap_or(u32::MAX),
    );
    bytes.extend_from_slice(canonical_request_without_cursor);
    let ctx_bytes = frozen_read::encode_context(read_context);
    frozen_read::encode_u32(&mut bytes, u32::try_from(ctx_bytes.len()).unwrap_or(u32::MAX));
    bytes.extend_from_slice(&ctx_bytes);
    frozen_read::digest(GRAPH_CURSOR_REQ_DOMAIN, &bytes)
}

pub(super) fn direction_tag(direction: TraversalDirection) -> u8 {
    match direction {
        TraversalDirection::Outgoing => 0,
        TraversalDirection::Incoming => 1,
        TraversalDirection::Both => 2,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn mint_cursor(
    connection: &Connection,
    operation: GraphCursorOp,
    request_digest: [u8; 32],
    effective_valid_at: i64,
    snapshot_binding: GraphSnapshotBinding,
    scope: &ScopePredicate,
    page_limit: u32,
    keyset: GraphCursorKeyset,
) -> Result<String, EngineError> {
    let (database_id, key) = frozen_read::page_cursor_material(connection)?;
    let nonce = crate::evidence::random_nonce()?;
    let payload = GraphCursorPayload {
        database_id,
        operation,
        request_digest,
        effective_valid_at,
        snapshot_binding,
        scope_digest: scope.frozen_digest(),
        ordering_version: ORDERING_VERSION,
        page_limit,
        keyset,
    };
    seal_cursor(&key, &nonce, &payload)
}

fn seal_cursor(
    key: &[u8],
    nonce: &[u8; 16],
    payload: &GraphCursorPayload,
) -> Result<String, EngineError> {
    let plaintext = encode_cursor_payload(payload);
    let ciphertext = xor_ctr_stream(key, nonce, &plaintext);
    let mac = compute_mac(key, nonce, &ciphertext);
    let encoded = format!(
        "{GRAPH_CURSOR_PREFIX}.{}.{}.{}",
        frozen_read::hex_encode(nonce),
        frozen_read::hex_encode(&ciphertext),
        frozen_read::hex_encode(&mac),
    );
    if encoded.len() > GRAPH_CURSOR_MAX_BYTES {
        return Err(GraphExpansionErrorV1::new(
            GraphExpansionErrorReasonV1::GraphExpansionBoundExceeded,
            "/nextCursor",
        )
        .into());
    }
    Ok(encoded)
}

pub(super) fn verify_cursor(
    connection: &Connection,
    raw: &str,
    expected_op: GraphCursorOp,
    expected_request_digest: [u8; 32],
    expected_scope: &ScopePredicate,
    expected_limit: u32,
    expected_snapshot: ExpectedSnapshotBinding,
) -> Result<GraphCursorPayload, EngineError> {
    let FramedCursor { nonce, ciphertext, mac: supplied_mac } = parse_framed_cursor(raw)?;
    let (database_id, key) = frozen_read::page_cursor_material(connection)?;
    let expected_mac = compute_mac(&key, &nonce, &ciphertext);
    if !frozen_read::constant_time_eq(&supplied_mac, &expected_mac) {
        return Err(PageError::new(PageErrorReason::CursorAuthenticationFailed, "/cursor").into());
    }
    let plaintext = xor_ctr_stream(&key, &nonce, &ciphertext);
    let payload = decode_cursor_payload(&plaintext)?;
    if payload.database_id != database_id {
        return Err(PageError::new(PageErrorReason::DatabaseMismatch, "/cursor").into());
    }
    if payload.scope_digest != expected_scope.frozen_digest() {
        return Err(PageError::new(PageErrorReason::CursorAuthenticationFailed, "/cursor").into());
    }
    if payload.operation != expected_op
        || payload.ordering_version != ORDERING_VERSION
        || payload.page_limit != expected_limit
        || payload.request_digest != expected_request_digest
    {
        return Err(PageError::new(PageErrorReason::CursorMismatch, "/cursor").into());
    }
    let scope_idx = usize::try_from(payload.keyset.scope_index()).unwrap_or(usize::MAX);
    if scope_idx >= expected_scope.read_scopes().len() {
        return Err(PageError::new(PageErrorReason::CursorMismatch, "/cursor").into());
    }
    match expected_snapshot {
        ExpectedSnapshotBinding::Frozen(expected_digest) => {
            if payload.snapshot_binding != GraphSnapshotBinding::FrozenTokenDigest(expected_digest)
            {
                return Err(PageError::new(PageErrorReason::CursorMismatch, "/cursor").into());
            }
        }
        ExpectedSnapshotBinding::Current { include_query_seed_state } => {
            match &payload.snapshot_binding {
                GraphSnapshotBinding::CurrentWatermarks(saved) => {
                    let live = frozen_read::capture_graph_snapshot_watermarks(
                        connection,
                        expected_scope,
                        include_query_seed_state,
                    )?;
                    if saved != &live {
                        return Err(EngineError::FrozenRead(FrozenReadError::new(
                            FrozenReadErrorReason::StateDrifted,
                            "/cursor",
                        )));
                    }
                }
                GraphSnapshotBinding::FrozenTokenDigest(_) => {
                    return Err(PageError::new(PageErrorReason::CursorMismatch, "/cursor").into());
                }
            }
        }
    }
    Ok(payload)
}

struct FramedCursor {
    nonce: [u8; 16],
    ciphertext: Vec<u8>,
    mac: [u8; 32],
}

fn parse_framed_cursor(raw: &str) -> Result<FramedCursor, EngineError> {
    if raw.len() > GRAPH_CURSOR_MAX_BYTES {
        return Err(PageError::new(PageErrorReason::CursorTooLarge, "/cursor").into());
    }
    if raw.is_empty() {
        return Err(cursor_malformed());
    }
    let mut parts = raw.split('.');
    let (Some(prefix), Some(nonce_hex), Some(ct_hex), Some(mac_hex), None) =
        (parts.next(), parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(cursor_malformed());
    };
    if prefix != GRAPH_CURSOR_PREFIX {
        return Err(cursor_malformed());
    }
    let nonce_bytes = frozen_read::hex_decode(nonce_hex).ok_or_else(cursor_malformed)?;
    let nonce: [u8; 16] = nonce_bytes.try_into().map_err(|_| cursor_malformed())?;
    let ciphertext = frozen_read::hex_decode(ct_hex).ok_or_else(cursor_malformed)?;
    if ciphertext.is_empty() {
        return Err(cursor_malformed());
    }
    let mac_bytes = frozen_read::hex_decode(mac_hex).ok_or_else(cursor_malformed)?;
    let mac: [u8; 32] = mac_bytes.try_into().map_err(|_| cursor_malformed())?;
    Ok(FramedCursor { nonce, ciphertext, mac })
}

fn xor_ctr_stream(key: &[u8], nonce: &[u8; 16], input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    for (block_idx, chunk) in input.chunks(32).enumerate() {
        let mut block_in = [0u8; 20];
        block_in[..16].copy_from_slice(nonce);
        block_in[16..].copy_from_slice(&(block_idx as u32).to_be_bytes());
        let mask = frozen_read::hmac_sha256(key, GRAPH_CURSOR_STREAM_DOMAIN, &block_in);
        out.extend(chunk.iter().zip(mask).map(|(b, m)| b ^ m));
    }
    out
}

fn compute_mac(key: &[u8], nonce: &[u8; 16], ciphertext: &[u8]) -> [u8; 32] {
    let mut authenticated =
        Vec::with_capacity(GRAPH_CURSOR_PREFIX.len() + 1 + nonce.len() + ciphertext.len());
    authenticated.extend_from_slice(GRAPH_CURSOR_PREFIX.as_bytes());
    authenticated.push(b'.');
    authenticated.extend_from_slice(nonce);
    authenticated.extend_from_slice(ciphertext);
    frozen_read::hmac_sha256(key, GRAPH_CURSOR_MAC_DOMAIN, &authenticated)
}

fn encode_cursor_payload(payload: &GraphCursorPayload) -> Vec<u8> {
    let mut bytes = Vec::new();
    frozen_read::encode_u32(&mut bytes, CURSOR_SCHEMA_VERSION);
    frozen_read::encode_string(&mut bytes, &payload.database_id);
    bytes.push(payload.operation.tag());
    bytes.extend_from_slice(&payload.request_digest);
    frozen_read::encode_i64(&mut bytes, payload.effective_valid_at);
    match &payload.snapshot_binding {
        GraphSnapshotBinding::FrozenTokenDigest(digest) => {
            bytes.push(0);
            bytes.extend_from_slice(digest);
        }
        GraphSnapshotBinding::CurrentWatermarks(wm) => {
            bytes.push(1);
            frozen_read::encode_u64(&mut bytes, wm.canonical_write_boundary);
            frozen_read::encode_u64(&mut bytes, wm.read_visibility_generation);
            frozen_read::encode_u64(&mut bytes, wm.dependency_generation);
            bytes.extend_from_slice(&wm.scope_watermark_tag);
        }
    }
    match &payload.scope_digest {
        None => bytes.push(0),
        Some(digest) => {
            bytes.push(1);
            bytes.extend_from_slice(digest);
        }
    }
    frozen_read::encode_u32(&mut bytes, payload.ordering_version);
    frozen_read::encode_u32(&mut bytes, payload.page_limit);
    match &payload.keyset {
        GraphCursorKeyset::Expand(k) => {
            frozen_read::encode_u32(&mut bytes, k.hop_count);
            frozen_read::encode_u32(&mut bytes, k.seed_ordinal);
            frozen_read::encode_string(&mut bytes, &k.predecessor_logical_id);
            bytes.push(k.terminal_direction);
            frozen_read::encode_string(&mut bytes, &k.terminal_edge_kind);
            frozen_read::encode_string(&mut bytes, &k.target_logical_id);
            frozen_read::encode_u32(&mut bytes, k.target_scope_index);
        }
        GraphCursorKeyset::Neighbors(k) => {
            frozen_read::encode_u32(&mut bytes, k.min_depth);
            frozen_read::encode_string(&mut bytes, &k.last_logical_id);
            frozen_read::encode_u32(&mut bytes, k.last_scope_index);
        }
    }
    bytes
}

fn decode_cursor_payload(bytes: &[u8]) -> Result<GraphCursorPayload, EngineError> {
    let mut reader = PayloadReader { bytes, offset: 0 };
    if reader.u32()? != CURSOR_SCHEMA_VERSION {
        return Err(cursor_malformed());
    }
    let database_id = reader.string()?;
    let operation = GraphCursorOp::from_tag(reader.u8()?).ok_or_else(cursor_malformed)?;
    let request_digest = reader.array32()?;
    let effective_valid_at = reader.i64()?;
    let snapshot_binding = match reader.u8()? {
        0 => GraphSnapshotBinding::FrozenTokenDigest(reader.array32()?),
        1 => GraphSnapshotBinding::CurrentWatermarks(GraphSnapshotWatermarks {
            canonical_write_boundary: reader.u64()?,
            read_visibility_generation: reader.u64()?,
            dependency_generation: reader.u64()?,
            scope_watermark_tag: reader.array32()?,
        }),
        _ => return Err(cursor_malformed()),
    };
    let scope_digest = match reader.u8()? {
        0 => None,
        1 => Some(reader.array32()?),
        _ => return Err(cursor_malformed()),
    };
    let ordering_version = reader.u32()?;
    let page_limit = reader.u32()?;
    let keyset = match operation {
        GraphCursorOp::GraphExpand => {
            let hop_count = reader.u32()?;
            let seed_ordinal = reader.u32()?;
            let predecessor_logical_id = reader.string()?;
            let terminal_direction = reader.u8()?;
            if terminal_direction > 2 {
                return Err(cursor_malformed());
            }
            let terminal_edge_kind = reader.string()?;
            let target_logical_id = reader.string()?;
            let target_scope_index = reader.u32()?;
            GraphCursorKeyset::Expand(GraphExpandKeyset {
                hop_count,
                seed_ordinal,
                predecessor_logical_id,
                terminal_direction,
                terminal_edge_kind,
                target_logical_id,
                target_scope_index,
            })
        }
        GraphCursorOp::GraphNeighbors => GraphCursorKeyset::Neighbors(GraphNeighborsKeyset {
            min_depth: reader.u32()?,
            last_logical_id: reader.string()?,
            last_scope_index: reader.u32()?,
        }),
    };
    let payload = GraphCursorPayload {
        database_id,
        operation,
        request_digest,
        effective_valid_at,
        snapshot_binding,
        scope_digest,
        ordering_version,
        page_limit,
        keyset,
    };
    if reader.offset != bytes.len() || encode_cursor_payload(&payload) != bytes {
        return Err(cursor_malformed());
    }
    Ok(payload)
}

struct PayloadReader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl PayloadReader<'_> {
    fn take(&mut self, count: usize) -> Result<&[u8], EngineError> {
        let end = self.offset.checked_add(count).ok_or_else(cursor_malformed)?;
        let slice = self.bytes.get(self.offset..end).ok_or_else(cursor_malformed)?;
        self.offset = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, EngineError> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, EngineError> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().map_err(|_| cursor_malformed())?))
    }

    fn u64(&mut self) -> Result<u64, EngineError> {
        Ok(u64::from_be_bytes(self.take(8)?.try_into().map_err(|_| cursor_malformed())?))
    }

    fn i64(&mut self) -> Result<i64, EngineError> {
        Ok(i64::from_be_bytes(self.take(8)?.try_into().map_err(|_| cursor_malformed())?))
    }

    fn string(&mut self) -> Result<String, EngineError> {
        let len = usize::try_from(self.u32()?).map_err(|_| cursor_malformed())?;
        String::from_utf8(self.take(len)?.to_vec()).map_err(|_| cursor_malformed())
    }

    fn array32(&mut self) -> Result<[u8; 32], EngineError> {
        self.take(32)?.try_into().map_err(|_| cursor_malformed())
    }
}

fn cursor_malformed() -> EngineError {
    PageError::new(PageErrorReason::CursorMalformed, "/cursor").into()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        #[test]
        fn graph_neighbors_cursor_payload_round_trips_and_refuses_truncation(
            database_id in "[0-9a-f]{32}",
            request_digest in any::<[u8; 32]>(),
            effective_valid_at in any::<i64>(),
            cwb in any::<u64>(),
            rvg in any::<u64>(),
            dep in any::<u64>(),
            wm_tag in any::<[u8; 32]>(),
            scope_digest in proptest::option::of(any::<[u8; 32]>()),
            page_limit in 1u32..=250u32,
            min_depth in 1u32..=3u32,
            last_logical_id in "[A-Za-z0-9._:-]{1,64}",
            last_scope_index in 0u32..16u32,
            key in any::<[u8; 32]>(),
            nonce in any::<[u8; 16]>(),
        ) {
            let payload = GraphCursorPayload {
                database_id,
                operation: GraphCursorOp::GraphNeighbors,
                request_digest,
                effective_valid_at,
                snapshot_binding: GraphSnapshotBinding::CurrentWatermarks(GraphSnapshotWatermarks {
                    canonical_write_boundary: cwb,
                    read_visibility_generation: rvg,
                    dependency_generation: dep,
                    scope_watermark_tag: wm_tag,
                }),
                scope_digest,
                ordering_version: ORDERING_VERSION,
                page_limit,
                keyset: GraphCursorKeyset::Neighbors(GraphNeighborsKeyset {
                    min_depth,
                    last_logical_id: last_logical_id.clone(),
                    last_scope_index,
                }),
            };
            let encoded = encode_cursor_payload(&payload);
            let decoded = decode_cursor_payload(&encoded).unwrap();
            prop_assert_eq!(&decoded, &payload);
            prop_assert_eq!(encode_cursor_payload(&decoded), encoded.clone());

            // Truncation at any byte offset fails closed with CursorMalformed
            for len in 0..encoded.len() {
                let refused = matches!(
                    decode_cursor_payload(&encoded[..len]),
                    Err(EngineError::Page(PageError {
                        reason: PageErrorReason::CursorMalformed,
                        ..
                    }))
                );
                prop_assert!(refused);
            }

            // Sealed cursor round-trips through HMAC-CTR framing and hides plaintext IDs
            let token = seal_cursor(&key, &nonce, &payload).unwrap();
            prop_assert!(token.starts_with("fdbgc1."));
            prop_assert!(token.len() <= GRAPH_CURSOR_MAX_BYTES);
            if last_logical_id.len() >= 8 {
                prop_assert!(!token.contains(&last_logical_id));
            }
            let FramedCursor { nonce: parsed_nonce, ciphertext: ct, mac } =
                parse_framed_cursor(&token).unwrap();
            prop_assert_eq!(parsed_nonce, nonce);
            prop_assert_eq!(compute_mac(&key, &parsed_nonce, &ct), mac);
            let unmasked = xor_ctr_stream(&key, &parsed_nonce, &ct);
            prop_assert_eq!(decode_cursor_payload(&unmasked).unwrap(), payload);
        }

        #[test]
        fn graph_expand_cursor_payload_round_trips_and_detects_single_bit_tamper(
            database_id in "[0-9a-f]{32}",
            request_digest in any::<[u8; 32]>(),
            token_digest in any::<[u8; 32]>(),
            effective_valid_at in any::<i64>(),
            page_limit in 1u32..=50u32,
            hop_count in 1u32..=3u32,
            seed_ordinal in 0u32..25u32,
            pred_id in "[A-Za-z0-9._:-]{1,32}",
            dir in 0u8..=2u8,
            edge_kind in "[a-z_]{1,16}",
            target_id in "[A-Za-z0-9._:-]{1,32}",
            target_scope_index in 0u32..16u32,
            key in any::<[u8; 32]>(),
            nonce in any::<[u8; 16]>(),
            flip_pos in 0usize..64usize,
        ) {
            let payload = GraphCursorPayload {
                database_id,
                operation: GraphCursorOp::GraphExpand,
                request_digest,
                effective_valid_at,
                snapshot_binding: GraphSnapshotBinding::FrozenTokenDigest(token_digest),
                scope_digest: None,
                ordering_version: ORDERING_VERSION,
                page_limit,
                keyset: GraphCursorKeyset::Expand(GraphExpandKeyset {
                    hop_count,
                    seed_ordinal,
                    predecessor_logical_id: pred_id.clone(),
                    terminal_direction: dir,
                    terminal_edge_kind: edge_kind,
                    target_logical_id: target_id.clone(),
                    target_scope_index,
                }),
            };
            let token = seal_cursor(&key, &nonce, &payload).unwrap();
            if target_id.len() >= 8 {
                prop_assert!(!token.contains(&target_id));
            }
            if pred_id.len() >= 8 {
                prop_assert!(!token.contains(&pred_id));
            }
            let FramedCursor { nonce: parsed_nonce, ciphertext: mut ct, mut mac } =
                parse_framed_cursor(&token).unwrap();
            let expected_mac = compute_mac(&key, &parsed_nonce, &ct);
            prop_assert_eq!(mac, expected_mac);

            // Flipping a bit in ciphertext breaks MAC verification
            let idx = flip_pos % ct.len();
            ct[idx] ^= 0x01;
            let tampered_ct_mac = compute_mac(&key, &parsed_nonce, &ct);
            prop_assert!(!frozen_read::constant_time_eq(&mac, &tampered_ct_mac));
            ct[idx] ^= 0x01;

            // Flipping a bit in nonce breaks MAC verification
            let mut tampered_nonce = parsed_nonce;
            tampered_nonce[flip_pos % tampered_nonce.len()] ^= 0x01;
            let tampered_nonce_mac = compute_mac(&key, &tampered_nonce, &ct);
            prop_assert!(!frozen_read::constant_time_eq(&mac, &tampered_nonce_mac));

            // Flipping a bit in MAC itself fails constant-time comparison
            let mac_idx = flip_pos % mac.len();
            mac[mac_idx] ^= 0x01;
            prop_assert!(!frozen_read::constant_time_eq(&mac, &expected_mac));
        }
    }
}
