use fathomdb_sdk::*;
#[test]
fn approved_stateless_functions_and_value_types_resolve_through_application_sdk() {
    let _: fn(&[EvidencePackInput], &EvidencePackOptions) -> Result<EvidencePack> = pack_evidence;
    let _: fn(
        &SearchHit,
        &CeHitObservation,
        &EvidenceSidecarEntryV1,
        &ResolvedEvidenceV1,
    ) -> Result<CeEvidenceMapping> = map_ce_winner_to_evidence;
    assert_eq!(pack_evidence(&[], &EvidencePackOptions { budget_bytes: 1 }).unwrap().bytes_used, 0);
    assert_eq!(
        pack_evidence(&[], &EvidencePackOptions { budget_bytes: 0 }).unwrap_err().kind(),
        ErrorKind::InvalidArgument
    );
}
