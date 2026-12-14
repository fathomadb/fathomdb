import { InvalidArgumentError } from "./errors.js";

/** Bounded grouping over a declared filterable property; quotas count returned rows. */
export interface CollapseOptions {
  collapseBy: string;
  maxPerGroup?: number;
}
/** Authorized source traversal status; completion does not imply exact ranking. */
export interface GroupingSourceDiagnostics {
  source: string;
  eligibleObservations: number | null;
  retainedCandidates: number;
  residentGroups: number;
  domainComplete: boolean;
  stopReason: string;
}
/** Executed selection stage; withheld observations remain null. */
export interface GroupingStageDiagnostics {
  stage: string;
  considered: number | null;
  retained: number;
  residentGroups: number;
  pruned: number | null;
}
/** Redacted bounded-selection receipt, without raw group keys or physical authority. */
export interface GroupingDiagnostics {
  schemaVersion: number;
  policyId: string;
  maxPerGroup: number;
  sources: GroupingSourceDiagnostics[];
  stages: GroupingStageDiagnostics[];
  returnedRows: number;
  returnedGroups: number;
  selectionPruned: boolean | null;
  sourceDomainsComplete: boolean;
}

function hasLoneSurrogate(value: string): boolean {
  for (let i = 0; i < value.length; i++) {
    const code = value.charCodeAt(i);
    if (code >= 0xd800 && code <= 0xdbff) {
      if (i + 1 >= value.length) return true;
      const next = value.charCodeAt(i + 1);
      if (next < 0xdc00 || next > 0xdfff) return true;
      i++;
    } else if (code >= 0xdc00 && code <= 0xdfff) {
      return true;
    }
  }
  return false;
}

/** Encode closed controls before native admission; throws InvalidArgumentError for invalid input. */
export function validateCollapse(value: CollapseOptions | undefined): string | undefined {
  if (value === undefined) return undefined;
  if (
    value === null ||
    typeof value !== "object" ||
    Array.isArray(value) ||
    Object.keys(value).some((key) => key !== "collapseBy" && key !== "maxPerGroup")
  ) {
    throw new InvalidArgumentError("invalid closed collapse options");
  }
  const name = value.collapseBy;
  if (
    typeof name !== "string" ||
    name.length === 0 ||
    Buffer.byteLength(name, "utf8") > 4096 ||
    name.includes("\u0000") ||
    name.includes("\u001e") ||
    hasLoneSurrogate(name)
  ) {
    throw new InvalidArgumentError(
      "collapseBy must be nonempty valid UTF-8, at most 4096 bytes, without NUL or RS",
    );
  }
  const quota = value.maxPerGroup === undefined ? 1 : value.maxPerGroup;
  if (typeof quota !== "number" || !Number.isSafeInteger(quota) || quota < 1 || quota > 100) {
    throw new InvalidArgumentError("maxPerGroup must be an integer in 1..=100");
  }
  return JSON.stringify({ collapse_by: name, max_per_group: quota });
}

interface NativeGrouping {
  schema_version: number;
  policy_id: string;
  max_per_group: number;
  sources: {
    source: string;
    eligible_observations: number | null;
    retained_candidates: number;
    resident_groups: number;
    domain_complete: boolean;
    stop_reason: string;
  }[];
  stages: {
    stage: string;
    considered: number | null;
    retained: number;
    resident_groups: number;
    pruned: number | null;
  }[];
  returned_rows: number;
  returned_groups: number;
  selection_pruned: boolean | null;
  source_domains_complete: boolean;
}

/** Decode only public diagnostic fields; absent grouping preserves the legacy result shape. */
export function mapNativeGrouping(
  encoded: string | null | undefined,
): { grouping?: GroupingDiagnostics } {
  if (encoded == null) return {};
  const raw = JSON.parse(encoded) as NativeGrouping;
  return {
    grouping: {
      schemaVersion: raw.schema_version,
      policyId: raw.policy_id,
      maxPerGroup: raw.max_per_group,
      sources: raw.sources.map((s) => ({
        source: s.source,
        eligibleObservations: s.eligible_observations,
        retainedCandidates: s.retained_candidates,
        residentGroups: s.resident_groups,
        domainComplete: s.domain_complete,
        stopReason: s.stop_reason,
      })),
      stages: raw.stages.map((s) => ({
        stage: s.stage,
        considered: s.considered,
        retained: s.retained,
        residentGroups: s.resident_groups,
        pruned: s.pruned,
      })),
      returnedRows: raw.returned_rows,
      returnedGroups: raw.returned_groups,
      selectionPruned: raw.selection_pruned,
      sourceDomainsComplete: raw.source_domains_complete,
    },
  };
}
