/** Return only exact bounded node declarations that actually declare property FTS. */
export function propertyChoices(catalog) {
  if(!catalog || catalog.evicted)return [];
  const length=value=>new TextEncoder().encode(value).length.toString();
  return (catalog.projections??[]).slice(0,200).filter(p=>(p.entity_class===undefined||p.entity_class==='node')&&typeof p.name==='string'&&p.name_complete!==false&&length(p.name)===p.name_bytes&&typeof p.roles==='string'&&length(p.roles)===p.roles_bytes&&p.roles.split(',').map(v=>v.trim()).includes('searchable')&&typeof p.recorded_tokenizer==='string'&&length(p.recorded_tokenizer)===p.tokenizer_bytes).map(p=>p.name);
}

/** Render exact integer epoch units only within the ECMAScript Date range. */
export function epochUTC(value,unit='seconds') {
  if(typeof value!=='string'||!/^[-]?\d+$/.test(value)||!['seconds','milliseconds'].includes(unit))return null;
  const ms=BigInt(value)*(unit==='seconds'?1000n:1n);
  if(ms>8640000000000000n||ms< -8640000000000000n)return null;
  return new Date(Number(ms)).toISOString();
}

/** Format a non-negative byte count using binary IEC units (B, KiB, MiB, GiB). */
export function formatBytes(value) {
  const n = Number(value);
  if (!Number.isFinite(n) || n < 0) return 'unknown';
  if (n < 1024) return `${Math.trunc(n)} B`;
  const units = ['KiB', 'MiB', 'GiB', 'TiB'];
  let scaled = n / 1024;
  let idx = 0;
  while (scaled >= 1024 && idx + 1 < units.length) {
    scaled /= 1024;
    idx++;
  }
  return `${scaled.toFixed(1)} ${units[idx]}`;
}

/** Format the read-only attachment posture for the Database inventory view. */
export function formatPosture(database) {
  if (database?.immutable === true) {
    return 'Read-only immutable';
  }
  return 'Read-only (coexists with active writer)';
}

/** Format WAL sidecar size, threshold, and growth warning for the Database inventory view. */
export function formatWalHealth(database) {
  const walExists = database?.wal_exists === true;
  const walBytes = Number(database?.wal_bytes ?? 0);
  const thresholdBytes = Number(database?.wal_warning_threshold_bytes ?? 64 * 1024 * 1024);
  const warning = database?.wal_growth_warning === true;

  if (!walExists) {
    return {
      summary: '0 B (no -wal sidecar)',
      warning: false,
      warningText: null,
    };
  }
  if (walBytes === 0) {
    return {
      summary: '0 B (-wal present, empty)',
      warning: false,
      warningText: null,
    };
  }
  const summary = `${formatBytes(walBytes)} (warning threshold: ${formatBytes(thresholdBytes)})`;
  return {
    summary,
    warning,
    warningText: warning
      ? `WAL growth warning: -wal (${formatBytes(walBytes)}) reached or exceeded the ${formatBytes(thresholdBytes)} warning threshold. Check for stalled WAL checkpointing, a long-running reader, or a stalled external Litestream replicator.`
      : null,
  };
}

/** Format a telemetry counter or gauge value, making D01 scope redaction explicit. */
export function formatMetricsCounter(value) {
  if (value === null) return 'Redacted (scoped session — D01)';
  if (value === undefined) return 'unavailable';
  if (typeof value === 'number' && Number.isFinite(value)) return String(value);
  return String(value);
}

/** Format a 24-bucket engine latency histogram snapshot using server-computed quantiles. */
export function formatHistogramSummary(hist) {
  if (!hist || !Number.isFinite(Number(hist.count)) || Number(hist.count) === 0) {
    return 'count 0 · no samples';
  }
  const p50 = hist.p50_us ?? 'n/a';
  const p95 = hist.p95_us ?? 'n/a';
  const p99 = hist.p99_us ?? 'n/a';
  return `count ${hist.count} · max ${hist.max_us} us · p50 <= ${p50} us · p95 <= ${p95} us · p99 <= ${p99} us`;
}

/** Parse an optional JSON array draft of F3 property predicates before submitting to /api. */
export function parsePredicateDraft(raw) {
  const text = String(raw ?? '').trim();
  if (!text) return { ok: true, value: [] };
  let parsed;
  try {
    parsed = JSON.parse(text);
  } catch {
    return {
      ok: false,
      message: 'Invalid predicate JSON: enter a JSON array of predicate objects.',
    };
  }
  if (!Array.isArray(parsed)) {
    return {
      ok: false,
      message: 'Invalid predicate JSON: expected a JSON array of predicate objects.',
    };
  }
  if (parsed.some((item) => !item || typeof item !== 'object' || Array.isArray(item))) {
    return {
      ok: false,
      message: 'Invalid predicate JSON: each entry must be a JSON object.',
    };
  }
  return { ok: true, value: parsed };
}

/** Format Schema 42 vector_retention posture cleanly for Inventory & Telemetry views. */
export function formatVectorRetention(value) {
  if (value === 'active_only') return 'active_only (active heads only)';
  if (value === 'all_revisions') return 'all_revisions (all revisions)';
  return typeof value === 'string' && value ? value : 'all_revisions (all revisions)';
}

/** Format scope-isolated _fathomdb_vector_chunks hygiene counters. */
export function formatVectorChunks(chunks) {
  const total = Number(chunks?.total_chunks ?? 0);
  const activeChunks = Number(chunks?.chunks_with_active_heads ?? 0);
  const live = Number(chunks?.live_vectors ?? 0);
  const active = Number(chunks?.active_head_vectors ?? 0);
  const nonActive = Number(chunks?.non_active_live_vectors ?? Math.max(0, live - active));
  const dead = Number(chunks?.dead_slots ?? 0);
  return {
    chunksRatio: `${activeChunks} / ${total}`,
    liveVectors: String(live),
    activeHeadVectors: String(active),
    nonActiveLiveVectors: String(nonActive),
    deadSlots: String(dead),
  };
}

/** Format ADR #107 GroupingDiagnostics concisely without inventing global counts. */
export function formatGroupingSummary(grouping) {
  if (!grouping || typeof grouping !== 'object') return null;
  const policy = grouping.policy_id ?? 'grouped';
  const groups = grouping.returned_groups ?? 0;
  const rows = grouping.returned_rows ?? 0;
  const maxPerGroup = grouping.max_per_group ?? 'n/a';
  const pruned =
    grouping.selection_pruned === null || grouping.selection_pruned === undefined
      ? 'unknown'
      : String(grouping.selection_pruned);
  const complete =
    grouping.source_domains_complete === undefined
      ? 'unknown'
      : String(grouping.source_domains_complete);
  return `${policy} · ${groups} groups / ${rows} rows (max ${maxPerGroup}/group) · pruned: ${pruned} · domains complete: ${complete}`;
}

/** Format Engine SoftFallback truthfully (branch only; never fabricate a reason). */
export function formatSoftFallback(sf) {
  if (!sf || typeof sf !== 'object' || typeof sf.branch !== 'string') return null;
  return `Soft fallback on ${sf.branch} branch (Engine emits branch only; hints inspect degradations, not soft_fallback).`;
}

/** Format an actuation receipt outcome label. */
export function formatReceiptOutcome(outcome) {
  const labels = {
    committed: 'committed',
    committed_closure_pending: 'committed (closure pending)',
    refused: 'refused',
    erased: 'erased (tombstone)',
  };
  return labels[outcome] ?? String(outcome ?? 'unknown');
}

/** Format an integrity section summary cleanly. */
export function formatIntegritySectionStatus(section) {
  if (!section || typeof section !== 'object') return 'unavailable';
  if (section.status === 'clean') return 'clean (0 findings)';
  if (section.status === 'skipped') return 'skipped';
  const count = Number(section.finding_count ?? section.findings?.length ?? 0);
  const redacted = Number(section.redacted_count ?? 0);
  const trunc = section.truncated ? ', truncated at section cap' : '';
  return `${count} finding${count === 1 ? '' : 's'}${redacted ? ` (${redacted} redacted)` : ''}${trunc}`;
}

/** Format body_bytes_summary from distributions. */
export function formatBodyBytesSummary(summary) {
  if (!summary || typeof summary !== 'object') return 'unavailable';
  const nonEmpty = Number(summary.non_empty_count ?? 0);
  const empty = Number(summary.empty_count ?? 0);
  if (nonEmpty === 0) {
    return `${nonEmpty} non-empty · ${empty} empty/null`;
  }
  const sampled = summary.percentiles_sampled ? ' (sampled)' : '';
  return `${nonEmpty} non-empty · ${empty} empty · min ${formatBytes(summary.min)} · p50 ${formatBytes(summary.p50)}${sampled} · p95 ${formatBytes(summary.p95)}${sampled} · max ${formatBytes(summary.max)}`;
}

/** Format binary-shortlist vs exact-L2 overlap ratio. */
export function formatStageOverlap(overlap) {
  if (!overlap || typeof overlap !== 'object') return 'unavailable';
  const hit = Number(overlap.exact_in_shortlist ?? 0);
  const total = Number(overlap.exact_top_count ?? 0);
  const recall = Number(overlap.recall_at_limit ?? 0);
  const pct = Number.isFinite(recall) ? `${(recall * 100).toFixed(1)}%` : 'n/a';
  return `${hit} / ${total} exact top neighbors captured in binary shortlist (recall ${pct})`;
}

/** Format a workspace bookmark validation status label. */
export function formatBookmarkStatus(status) {
  const labels = {
    valid: 'valid',
    changed: 'changed',
    withheld_or_missing: 'withheld_or_missing',
    needs_revalidate: 'needs_revalidate',
  };
  return labels[status] ?? String(status ?? 'unknown');
}

/** Format a filtered export receipt into a concise status summary. */
export function formatFilteredExportSummary(result) {
  if (!result || typeof result !== 'object') return 'unavailable';
  const status = result.status ?? 'unknown';
  const fmt = result.format ?? 'unknown';
  const rows = Number(result.rows_exported ?? 0);
  const withheld = Number(result.withheld_rows ?? 0);
  const bytes = formatBytes(Number(result.bytes_written ?? 0));
  const trunc = result.truncated ? ` · truncated (${result.truncation_reason ?? 'cap'})` : '';
  const formula = result.csv_formula_neutralized ? ' · CSV formulas neutralized' : '';
  return `Export ${status} (${fmt}): ${rows} row${rows === 1 ? '' : 's'} exported, ${withheld} withheld, ${bytes}${trunc}${formula} -> ${result.path ?? ''}`;
}

/** Extract, deduplicate, and cap handles from query/result items for filtered handle export. */
export function dedupeExportHandles(items, max = 500) {
  const seen = new Set();
  const out = [];
  const cap = Math.max(0, Math.min(500, Number(max) || 500));
  const add = (handle) => {
    if (typeof handle !== 'string' || !handle || seen.has(handle) || out.length >= cap) return;
    seen.add(handle);
    out.push(handle);
  };
  for (const item of items ?? []) {
    if (!item || typeof item !== 'object') continue;
    if (typeof item.handle === 'string') add(item.handle);
    for (const target of item.origin?.targets ?? []) {
      if (target && typeof target.handle === 'string') add(target.handle);
    }
  }
  return out;
}
