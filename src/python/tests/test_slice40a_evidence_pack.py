"""Approved exact-source rendering through the owned installed Python SDK."""
from __future__ import annotations

import hashlib
from dataclasses import replace

import fathomdb as f
from fathomdb.errors import InvalidArgumentError
import pytest
from hypothesis import given, settings, strategies as st


def resolved(body: str) -> f.ResolvedEvidenceV1:
    return f.ResolvedEvidenceV1(
        logical_id="doc", artifact_revision_id="artifact-1", source_id="source-1",
        source_version_id="version-1", source_revision_id="revision-1", locator={"kind": "whole_body"},
        canonical_source_body=body, evidence_text=body, canonical_source_hash=hashlib.sha256(body.encode()).hexdigest(),
        effective_valid_at=1, artifact_lifecycle=f.EvidenceArtifactLifecycleV1(kind="node", state="active", superseded=False),
        source_lifecycle_state="active", projection_origin=f.EvidenceProjectionOriginV1(artifact_class="node", representative_arm="text", projection_generation_id="generation"),
        retrieval_contribution=f.EvidenceContributionV1(vector_rank=None,text_rank=1,graph_rank=None,fused_score=.1,ce_score=None,blended_score=.1,importance=None,confidence=None),dependency=None,
    )


def item(body: str) -> f.EvidencePackInput:
    return f.EvidencePackInput("opaque-ref", resolved(body))


def test_exact_utf8_map_total_budget_and_positional_omissions() -> None:
    source = resolved("Aé😀Z")
    selected = f.EvidencePackInput("opaque-ref", source, {"kind":"utf8_bytes","start_inclusive":"1","end_exclusive":"7"})
    packed = f.pack_evidence([selected], f.EvidencePackOptions(11))
    assert packed.text == "[e1]\né😀"
    assert packed.bytes_used == 11
    entry = packed.entries[0]
    assert (entry.label,entry.source_start_byte,entry.source_end_byte,entry.rendered_start_byte,entry.rendered_end_byte) == ("e1",1,7,5,11)
    packed = f.pack_evidence([item("too long"),item("é"),item("")], f.EvidencePackOptions(7))
    assert packed.text == "[e2]\né"
    assert [entry.status for entry in packed.entries] == ["budget_exceeded","emitted","empty_span"]
    duplicate = item("x")
    assert f.pack_evidence([duplicate,duplicate],f.EvidencePackOptions(14)).text == "[e1]\nx\n\n[e2]\nx"
    assert f.pack_evidence([],f.EvidencePackOptions(1)).bytes_used == 0


def test_bounded_iteration_and_invalid_unicode_counts_or_source_refuse() -> None:
    consumed = []
    def too_many():
        for i in range(1000):
            consumed.append(i)
            yield item("x")
    with pytest.raises(InvalidArgumentError):
        f.pack_evidence(too_many(),f.EvidencePackOptions(1))
    assert len(consumed) == 51
    for budget in [0,True,1.5,65537]:
        with pytest.raises(InvalidArgumentError):
            f.pack_evidence([],f.EvidencePackOptions(budget))  # type: ignore[arg-type]
    with pytest.raises(InvalidArgumentError):
        f.pack_evidence([f.EvidencePackInput("\ud800",resolved("x"))],f.EvidencePackOptions(1))
    with pytest.raises(InvalidArgumentError):
        f.pack_evidence([f.EvidencePackInput("ref",replace(resolved("x"),evidence_text="fake"))],f.EvidencePackOptions(1))
    for coordinate in ["00", "18446744073709551616", 0]:
        with pytest.raises(InvalidArgumentError):
            f.pack_evidence([f.EvidencePackInput("ref",resolved("é"),{"kind":"utf8_bytes","start_inclusive":coordinate,"end_exclusive":"2"})],f.EvidencePackOptions(7))  # type: ignore[arg-type]


@given(st.text(alphabet=st.characters(blacklist_categories=("Cs",)),max_size=64),st.integers(min_value=1,max_value=512))
@settings(max_examples=40,deadline=None)
def test_property_source_rendered_roundtrip(body: str, budget: int) -> None:
    packed=f.pack_evidence([item(body),item(body)],f.EvidencePackOptions(budget))
    assert packed.bytes_used==len(packed.text.encode())<=budget
    for entry in packed.entries:
        if entry.status=="emitted":
            assert body.encode()[entry.source_start_byte:entry.source_end_byte] == packed.text.encode()[entry.rendered_start_byte:entry.rendered_end_byte]


def test_ce_winner_mapping_is_structural_and_never_substitutes_source() -> None:
    source=replace(resolved("Aé😀Z"),locator={"kind":"utf8_bytes","start_inclusive":"1","end_exclusive":"7"},evidence_text="é😀")
    hit=f.SearchHit(f.IdSpace("logical","doc"),"doc","é😀",1.0,"text")
    observation=f.CeHitObservation(result_index=0,record_id="l:doc",record_version="opaque-version",entity_class="node",raw_logit=0.0,ce_score=.5,status="measured",winner_span=f.CeWinnerSpan(start_byte=0,end_byte=2,body_sha256=hashlib.sha256("é😀".encode()).hexdigest()))
    sidecar=f.EvidenceSidecarEntryV1(0,"artifact-1","ref")
    result=f.map_ce_winner_to_evidence(hit,observation,sidecar,source)
    assert (result.status,result.source_start_byte,result.source_end_byte)==("mapped",1,3)
    assert f.map_ce_winner_to_evidence(hit,replace(observation,status="failed_fallback"),sidecar,source).reason=="winner_unavailable"
    assert f.map_ce_winner_to_evidence(hit,observation,replace(sidecar,artifact_revision_id="other"),source).reason=="identity_mismatch"
    changed=replace(hit,body="different")
    observed=replace(observation,winner_span=f.CeWinnerSpan(0,2,hashlib.sha256(b"different").hexdigest()))
    assert f.map_ce_winner_to_evidence(changed,observed,sidecar,source).reason=="body_mismatch"


def test_real_frozen_resolver_and_erasure_keep_authority(db_path: str) -> None:
    engine=f.Engine.open(db_path,use_default_embedder=False)
    try:
        engine.write([{"kind":"doc","body":"wombat é😀","source_id":"pack-source","logical_id":"doc","provenance":{"schema_version":1,"role":"canonical","artifact_revision_id":"pack-revision","source_version_id":"pack-version"}}])
        frozen=engine.freeze_read_context(f.ReadContextV1())
        result=engine.search_with_evidence(f.EvidenceSearchRequestV1(query="wombat",context=frozen))
        reference=result.evidence[0].evidence_ref
        request=f.EvidenceResolveManyRequestV1((reference,reference),frozen)
        items=engine.resolve_evidence_many(request)
        packed=f.pack_evidence([f.EvidencePackInput(reference,item.resolved) for item in items if item.resolved is not None],f.EvidencePackOptions(100))
        assert packed.text=="[e1]\nwombat é😀\n\n[e2]\nwombat é😀"
        engine.erase_source("pack-source")
        try:
            refused=engine.resolve_evidence_many(request)
        except f.EvidenceError:
            pass
        else:
            assert all(item.status=="refused" for item in refused)
    finally:
        engine.close()


def test_plain_malformed_participating_carriers_are_invalid_argument() -> None:
    source=resolved("é😀")
    hit=f.SearchHit(f.IdSpace("logical","doc"),"doc","é😀",1.0,"text")
    observed=f.CeHitObservation(0,"l:doc","opaque","node",0.0,.5,"measured",f.CeWinnerSpan(0,2,hashlib.sha256("é😀".encode()).hexdigest()))
    side=f.EvidenceSidecarEntryV1(0,"artifact-1","ref")
    with pytest.raises(InvalidArgumentError):
        f.pack_evidence(123,f.EvidencePackOptions(8))  # type: ignore[arg-type]
    with pytest.raises(InvalidArgumentError):
        f.pack_evidence([f.EvidencePackInput("ref",replace(source,projection_origin=None))],f.EvidencePackOptions(8))  # type: ignore[arg-type]
    for bad_hit,bad_observed in [(replace(hit,id=None),observed),(hit,replace(observed,winner_span={})),(hit,replace(observed,raw_logit=10**10000))]:  # type: ignore[arg-type]
        with pytest.raises(InvalidArgumentError):
            f.map_ce_winner_to_evidence(bad_hit,bad_observed,side,source)


def test_closed_status_refuses_before_serialization(monkeypatch: pytest.MonkeyPatch) -> None:
    from fathomdb import _sdk_evidence_pack as helper
    def forbidden_encode(_value):
        raise AssertionError("malformed primitive reached serialization")
    monkeypatch.setattr(helper,"_encode",forbidden_encode)
    source=resolved("é😀")
    hit=f.SearchHit(f.IdSpace("logical","doc"),"doc","é😀",1.0,"text")
    side=f.EvidenceSidecarEntryV1(0,"artifact-1","ref")
    observed=f.CeHitObservation(0,"l:doc","opaque","node",0.0,.5,"measured",None)
    for bad_status in [object(),"x"*1024*1024]:
        with pytest.raises(InvalidArgumentError):
            f.map_ce_winner_to_evidence(hit,replace(observed,status=bad_status),side,source)  # type: ignore[arg-type]


def test_byte_admission_never_encodes_a_whole_oversized_string() -> None:
    class NoWholeEncode(str):
        def encode(self, *_args, **_kwargs):
            raise AssertionError("whole-string UTF8 copy preceded admission")
    oversized=NoWholeEncode("😀"*(2*1024*1024+1))
    source=replace(resolved("x"),canonical_source_body=oversized)
    with pytest.raises(InvalidArgumentError):
        f.pack_evidence([f.EvidencePackInput("ref",source)],f.EvidencePackOptions(1))
    first=replace(resolved("x"),canonical_source_body="x"*(4*1024*1024))
    second=replace(resolved("x"),canonical_source_body=NoWholeEncode("x"*(5*1024*1024)))
    with pytest.raises(InvalidArgumentError):
        f.pack_evidence([f.EvidencePackInput("ref",first),f.EvidencePackInput("ref",second)],f.EvidencePackOptions(1))


def test_user_iterator_exception_is_not_swallowed() -> None:
    def broken():
        raise RuntimeError("caller iterator failure")
        yield item("x")
    with pytest.raises(RuntimeError,match="caller iterator failure"):
        f.pack_evidence(broken(),f.EvidencePackOptions(1))


def test_pack_evidence_rejects_strings_bytes_mappings_and_non_iterable_getitem() -> None:
    class NonIterableGetItem:
        def __getitem__(self, key: int) -> f.EvidencePackInput:
            raise KeyError(key)

    for bad_inputs in [
        "",
        "abc",
        b"",
        bytearray(),
        memoryview(b""),
        {},
        {"a": item("x")},
        123,
        NonIterableGetItem(),
    ]:
        with pytest.raises(InvalidArgumentError):
            f.pack_evidence(bad_inputs, f.EvidencePackOptions(64))  # type: ignore[arg-type]

    # Generator input remains supported.
    packed = f.pack_evidence((item(s) for s in ["alpha", "beta"]), f.EvidencePackOptions(64))
    assert packed.text == "[e1]\nalpha\n\n[e2]\nbeta"
