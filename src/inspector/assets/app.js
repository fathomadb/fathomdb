import {
  propertyChoices,
  epochUTC,
  formatBytes,
  formatPosture,
  formatWalHealth,
  formatMetricsCounter,
  formatHistogramSummary,
  parsePredicateDraft,
  formatVectorRetention,
  formatVectorChunks,
  formatGroupingSummary,
  formatSoftFallback,
  formatReceiptOutcome,
  formatIntegritySectionStatus,
  formatBodyBytesSummary,
  formatStageOverlap,
  formatBookmarkStatus,
  formatFilteredExportSummary,
  dedupeExportHandles,
} from "/presentation.mjs";
import { entries, comparisonPage, canonicalCorrespondence } from "/comparison.mjs";
const BUILD = "__INSPECTOR_BUILD__";
const root = document.getElementById("app"),
  notice = document.getElementById("notice");
let visibilityKey = null,
  cacheVersion = 0,
  polling = false;
let pair,
  initialPath = "",
  view,
  history = [],
  epoch = 0,
  serial = 0,
  navigation = 0,
  activeScope = null,
  discoveredScopes = [],
  lastDatabaseIdentity = null,
  maintenanceState = freshMaintenanceState(),
  workspaceState = freshWorkspaceState();
const MAX_SESSION_HISTORY = 50;
const MAX_SAVED_QUERIES = 64;
const MAX_BOOKMARKS = 100;
const WORKSPACE_QUERY_OPS = new Set([
  "page",
  "lexical",
  "serving",
  "distributions",
  "lexical_stored_history",
  "actuation_receipts",
]);
function freshWorkspaceState() {
  return {
    history: [],
    savedQueries: [],
    bookmarks: [],
    nextId: 1,
    saveDestination: "",
    loadPath: "",
    saveBusy: false,
    loadBusy: false,
    revalidateBusy: false,
    saveResult: null,
    saveError: null,
    loadResult: null,
    loadError: null,
  };
}
function nextWorkspaceId(prefix) {
  const n = workspaceState.nextId++;
  return `${prefix}-${n}`;
}
function sanitizeWorkspaceLabel(raw, fallback = "item") {
  const cleaned = String(raw ?? "")
    .replace(/[\u0000-\u001F\u007F-\u009F]/g, " ")
    .replace(/\s+/g, " ")
    .trim();
  const base = cleaned || fallback;
  const enc = new TextEncoder();
  if (enc.encode(base).length <= 256) return base;
  let out = "";
  let used = 0;
  for (const ch of base) {
    const chBytes = enc.encode(ch).length;
    if (used + chBytes > 256) break;
    out += ch;
    used += chBytes;
  }
  return out.trim() || fallback;
}
function boundedExpectedId(value, maxBytes, totalBytesHint = null, allowEmpty = false) {
  if (typeof value !== "string") return null;
  if (!allowEmpty && value.length === 0) return null;
  if (value.includes("\0")) return null;
  if (totalBytesHint !== null && totalBytesHint !== undefined) {
    const hinted = Number(totalBytesHint);
    if (Number.isFinite(hinted) && hinted > maxBytes) return null;
  }
  if (new TextEncoder().encode(value).length > maxBytes) return null;
  return value;
}
function formatQueryLabel(req) {
  if (!req || typeof req !== "object") return "query";
  if (req.op === "page") {
    const f = req.filter ?? {};
    const parts = [req.class ?? "node"];
    if (f.state) parts.push(`state=${f.state}`);
    if (f.kind) parts.push(`kind=${f.kind}`);
    if (f.identity) parts.push(`id=${f.identity}`);
    if (f.scope !== undefined) parts.push(`scope=${f.scope === "" ? '""' : f.scope}`);
    return sanitizeWorkspaceLabel(`Browse ${parts.join(" · ")}`, "Browse query");
  }
  if (req.op === "lexical") {
    return sanitizeWorkspaceLabel(`Lexical (${req.route ?? "body"}): ${req.query ?? ""}`, "Lexical query");
  }
  if (req.op === "serving") {
    return sanitizeWorkspaceLabel(`Hybrid serving: ${req.query ?? ""}`, "Hybrid serving query");
  }
  if (req.op === "distributions") {
    return sanitizeWorkspaceLabel(
      `Distributions (${req.class ?? "node"}${req.kind ? ` · ${req.kind}` : ""})`,
      "Distributions query",
    );
  }
  if (req.op === "lexical_stored_history") {
    return sanitizeWorkspaceLabel(
      `Stored FTS (${req.table ?? "search_index"}${req.query ? `: ${req.query}` : ""})`,
      "Stored FTS query",
    );
  }
  if (req.op === "actuation_receipts") {
    return sanitizeWorkspaceLabel(
      `Actuation receipts${req.outcome ? ` (${req.outcome})` : ""}`,
      "Actuation receipts query",
    );
  }
  return sanitizeWorkspaceLabel(String(req.op ?? "query"), "query");
}
function sanitizePortableQuery(req) {
  const clean = structuredClone(req);
  if (clean.op === "actuation_receipts") delete clean.after;
  return clean;
}
function recordQueryHistory(request) {
  if (!request || !WORKSPACE_QUERY_OPS.has(request.op)) return;
  const clean = sanitizePortableQuery(request);
  const serialized = JSON.stringify(clean);
  if (new TextEncoder().encode(serialized).length > 16384) return;
  const label = formatQueryLabel(clean);
  const existingIdx = workspaceState.history.findIndex(
    (entry) => JSON.stringify(entry.request) === serialized,
  );
  if (existingIdx >= 0) workspaceState.history.splice(existingIdx, 1);
  workspaceState.history.unshift({
    id: nextWorkspaceId("h"),
    label,
    op: clean.op,
    request: clean,
    recordedAt: new Date().toISOString(),
  });
  if (workspaceState.history.length > MAX_SESSION_HISTORY) {
    workspaceState.history.length = MAX_SESSION_HISTORY;
  }
}
function freshMaintenanceState() {
  return {
    backup: { destination: "", busy: false, result: null, error: null },
    export: {
      destination: "",
      format: "dir",
      include_vectors: false,
      include_audit: false,
      busy: false,
      result: null,
      error: null,
    },
  };
}
function updateDiscoveredScopes(catalog) {
  if (Array.isArray(catalog?.scopes)) {
    discoveredScopes = catalog.scopes.map((entry) => ({ ...entry }));
  }
  if (catalog?.database?.identity) {
    lastDatabaseIdentity = {
      id: catalog.database.identity,
      schema: catalog.database.schema ?? 42,
    };
  }
}
function isMultiScope() {
  return discoveredScopes.length > 1 || discoveredScopes.some((entry) => entry.scope !== "");
}
function scopeLabel(value) {
  if (value === null || value === undefined) return "All visible scopes";
  return value === "" ? '"" (default scope)' : String(value);
}
function decodeScopeOption(raw) {
  if (raw === "__all__" || raw === "__default__") return null;
  return raw.startsWith("scope:") ? raw.slice(6) : raw;
}
function buildScopeSelect(ariaLabel, selected, includeDefaultUnscoped = false) {
  const select = el("select", null, { "aria-label": ariaLabel });
  if (includeDefaultUnscoped) {
    select.append(el("option", 'Default scope (unscoped "")', { value: "__default__" }));
  } else {
    select.append(el("option", "All visible scopes", { value: "__all__" }));
  }
  const seen = new Set();
  for (const entry of discoveredScopes) {
    seen.add(entry.scope);
    const counts =
      entry.total !== undefined
        ? ` (${entry.total} total: ${entry.node} nodes, ${entry.edge} edges, ${entry.current} current, ${entry.log} log)`
        : "";
    select.append(
      el("option", `${scopeLabel(entry.scope)}${counts}`, { value: `scope:${entry.scope}` }),
    );
  }
  if (selected !== null && selected !== undefined && !seen.has(selected)) {
    select.append(el("option", scopeLabel(selected), { value: `scope:${selected}` }));
  }
  select.value =
    selected === null || selected === undefined
      ? includeDefaultUnscoped
        ? "__default__"
        : "__all__"
      : `scope:${selected}`;
  return select;
}
const observations = new Map();
const pins = {A:{id:null,version:0}, B:{id:null,version:0}};
let comparisonBytes=0, feedbackSerial=0;
const cacheCap=20*1024*1024;
const bytes=value=>new TextEncoder().encode(JSON.stringify(value)).length;
function scrubDOM(node) {
  if(!node)return;
  for(const child of [...node.children])scrubDOM(child);
  node.replaceChildren();
}
function clearComparison() {
  comparisonBytes=0;
  for(const saved of [view,...history])if(saved?.kind==="comparison") {
    saved.returnFocusText=saved.returnFocus?.textContent??saved.returnFocusText;
    saved.returnFocus=null;scrubDOM(saved.workspace);saved.workspace=null;
  }
}
function cacheBytes() {return comparisonBytes+Object.values(pins).reduce((n,p)=>n+(p.descriptor?bytes(p.descriptor)*2+1024:0),0)+[...observations.values()].reduce((n,item)=>n+item.bytes+item.clear.size*1024,0);}
function disposeView(saved) {
  if(!saved)return;
  scrubDOM(saved.workspace);saved.workspace=null;saved.returnFocus=null;
  for(const item of observations.values())item.clear.delete(saved);
}

function el(tag, text, attrs = {}) {
  const n = document.createElement(tag);
  if (text !== undefined && text !== null) n.textContent = String(text);
  for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, String(v));
  return n;
}
function button(label, action, attrs = {}) {
  const b = el("button", label, attrs);
  b.addEventListener("click", () => run(action));
  return b;
}
function recordDisplay(parent, preview) {
  if(!preview)return;
  if(preview.state==="available"){
    parent.append(el("p",`${preview.text}${preview.complete?"":"…"}`,{class:"record-display"}));return;
  }
  const reasons={no_display_field:"no stored title/name in the inspected body",oversize_not_inspected:"body exceeds bounded preview limit",preview_budget_exhausted:"shared preview budget exhausted",null:"stored body is null"};
  parent.append(el("p",`Stored label unavailable: ${reasons[preview.state]??"unavailable in this observation"}; use exact identity.`,{class:"record-display-fallback muted"}));
}
function attachmentStatus() {
  document.getElementById("session-status").textContent = pair?.attachment ? "Attached database · read-only Engine session." : "Local session authenticated. No database attached.";
}
function say(text) {
  notice.textContent = text;
}
function clear() {
  root.replaceChildren();
  root.setAttribute("aria-busy", "false");
}
function strip(value) {
  if (value && typeof value === "object") {
    for (const key of Object.keys(value)) {
      strip(value[key]);
      delete value[key];
    }
  }
}
function evict(value, item) {
  const context = value.context ? structuredClone(value.context) : null;
  for (const saved of [view, ...history])
    if (saved && (saved.data === value || saved.source === value)) {
      saved.context = context;
      if(saved.source===value&&saved.data!==value&&!saved.data?.evicted)saved.returnFocusText=saved.returnFocus?.textContent??saved.returnFocusText;
      else delete saved.returnFocusText;
      scrubDOM(saved.workspace);saved.workspace=null;saved.returnFocus=null;
      if(view===saved)queueMicrotask(()=>{if(view===saved)render();});
    }
  for(const clear of item?.clear?.values()??[])clear();
  item?.clear?.clear();
  for(const slot of Object.values(pins))if(slot.id===value.observation){slot.id=null;slot.descriptor=null;slot.version++;slot.state="evicted or invalidated";clearComparison();}
  strip(value);
  value.evicted = true;
}
function invalidate(message) {
  cacheVersion++;
  for (const item of observations.values()) evict(item.data, item);
  observations.clear();
  // Scrub cached bookmark previews and handles on visibility drift while preserving structural locators.
  for (const bm of workspaceState.bookmarks) {
    bm.record = null;
    bm.handle = null;
    bm.changes = [];
    if (bm.status !== "withheld_or_missing") {
      bm.status = "needs_revalidate";
    }
  }
  if (view) render();
  say(message);
}
function acceptContext(context) {
  if (!context) return;
  const key = JSON.stringify([
    context.attachment,
    context.visibility_generation,
    context.visibility_nonce,
    context.projection_generation,
    context.dependency_generation,
  ]);
  if (visibilityKey !== null && visibilityKey !== key)
    invalidate("Database observation changed. Cached values cleared; refresh explicitly.");
  visibilityKey = key;
}
function observe(value,request) {
  const id = ++serial;
  Object.defineProperty(value, "observation", { value: id });
  observations.set(id, {
    data: value,
    bytes: bytes(value)*2+bytes(request)*2+1024,
    request: structuredClone(request),
    clear: new Map(),
  });
  while (
    [...observations.values()].reduce((n,x)=>n+(x.data.nodes?.length??0)+(x.data.edges?.length??0)+(x.data.scope?.route==="actual_serving_graph_evidence"?(x.data.items?.length??0)*4:0),0)>500 ||
    observations.size > 10 ||
    cacheBytes() > cacheCap
  ) {
    const [old, item] = observations.entries().next().value;
    observations.delete(old);
    evict(item.data, item);
    say(
      "An earlier observation was evicted. Its locator is retained; refresh explicitly to read again.",
    );
  }
  return value;
}
function bind(value, clear) {
  const item = observations.get(value.observation);
  if (item) item.clear.set(view,clear);
}
function forget() {
  visibilityKey = null;
  clearComparison();
  for(const item of observations.values())evict(item.data,item);
  observations.clear();
  for(const slot of Object.values(pins)){slot.id=null;slot.descriptor=null;slot.version++;delete slot.state;}
  for(const saved of [view,...history])disposeView(saved);
  history = [];
  epoch++;
  view = null;
  activeScope = null;
  discoveredScopes = [];
  lastDatabaseIdentity = null;
  maintenanceState = freshMaintenanceState();
  workspaceState = freshWorkspaceState();
  attachmentStatus();
}
async function api(request, retain = true, accept = () => true, options = {}) {
  const at = epoch,
    version = cacheVersion;
  root.setAttribute("aria-busy", "true");
  let response, data;
  try {
    response = await fetch("/api", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ ...pair, request }),
    });
    data = await response.json();
  } catch (error) {
    if (at !== epoch || !accept()) throw Object.assign(error, { silent: true });
    throw error;
  } finally {
    if (at === epoch && accept()) root.setAttribute("aria-busy", "false");
  }
  if (at !== epoch || !accept()) throw Object.assign(Error("superseded"), { silent: true });
  if (version !== cacheVersion) throw Error("This response was invalidated; refresh explicitly.");
  if ("attachment" in data) { pair.attachment = data.attachment; attachmentStatus(); }
  if (request.op === "attach" && data.status === "complete") say("");
  if (!response.ok || !["complete", "partial"].includes(data.status)) {
    const localFailure =
      options?.preserveViewOnFailure === true ||
      (Array.isArray(options?.localFailureCodes) &&
        options.localFailureCodes.includes(data.error));
    const invalidateOnRefusal = options?.invalidateOnRefusal ?? retain;
    if (
      data.status === "cancelled" ||
      ("attachment" in data && data.attachment === null && request.op !== "detach")
    ) {
      forget();
      selector();
    } else if (
      !localFailure &&
      pair.attachment &&
      (data.status === "expired" ||
        (invalidateOnRefusal && ["refused", "unavailable"].includes(data.status)))
    ) {
      invalidate("This observation is no longer readable. Refresh explicitly.");
    }
    throw Object.assign(Error(data.error ?? data.status), { details: data });
  }
  acceptContext(data.context);
  if (retain) recordQueryHistory(request);
  return retain ? observe(data, request) : data;
}
async function validate(current, accept = () => true) {
  const at = epoch;
  try {
    const handles = new Set(), metadataHandles = new Set();
    if (current?.kind === "detail") {
      handles.add(current.handle);
      if (current.data?.origin_reference) handles.add(current.data.origin_reference.handle);
      const data = current.associations;
      if (data && !data.evicted) {
        for (const link of data.links) for (const target of link.targets) handles.add(target.handle);
        for (const attribute of data.attributes) if (attribute.handle) handles.add(attribute.handle);
      }
      for (const target of current.associationsExtraTargets ?? [])
        if (target?.handle) handles.add(target.handle);
    } else if (current?.kind === "graph_evidence") {
      const item=observations.get(current.data?.observation);
      if(item)collectComparisonHandles(item,handles,metadataHandles);
    } else if (current?.kind === "graph" || current?.kind === "investigation") {
      handles.add(current.handle);
      for(const data of [current.data,current.native]) {
        if(!data||data.evicted)continue;
        for(const record of [...(data.nodes??[]),...(data.edges??[]),...(data.revisions??[])])handles.add(record.handle);
        for(const link of data.links??[])if(link.target)handles.add(link.target.handle);
        for(const item of data.items??[])for(const record of [item.target,item.terminal_edge,...(item.origin_records??[])])if(record)handles.add(record.handle);
      }
      for(const link of current.extraLinks??[])if(link?.target?.handle)handles.add(link.target.handle);
    } else if (current?.kind === "actuation_receipts") {
      for (const receipt of current.data?.items ?? [])
        for (const target of receipt.affected_targets ?? [])
          if (target?.handle) handles.add(target.handle);
    } else if (current?.kind === "health") {
      for (const finding of current.dpiData?.findings ?? [])
        for (const target of finding.targets ?? [])
          if (target?.handle) handles.add(target.handle);
    } else if (current?.kind === "stored_fts") {
      for (const item of current.data?.items ?? [])
        for (const origin of item.origin?.targets ?? [])
          if (origin?.handle) handles.add(origin.handle);
    } else if (current?.kind === "vector") {
      if(current.handle)handles.add(current.handle);
      for(const data of [current.source,current.data]){
        if(data?.scope?.origin?.handle)handles.add(data.scope.origin.handle);
        if(data?.seed?.origin?.handle)handles.add(data.seed.origin.handle);
        for(const item of data?.items??[])for(const origin of item.origin?.targets??[])handles.add(origin.handle);
        for(const item of data?.binary_shortlist??[])for(const origin of item.origin?.targets??[])if(origin?.handle)handles.add(origin.handle);
        for(const item of data?.exact_neighbors??[])for(const origin of item.origin?.targets??[])if(origin?.handle)handles.add(origin.handle);
        for(const pt of data?.projection?.points??[])if(pt?.handle)handles.add(pt.handle);
      }
    } else if (current?.kind === "lexical") {
      if (current.handle) handles.add(current.handle);
      for (const item of current.data?.items ?? [])
        for (const origin of item.origin?.targets ?? []) handles.add(origin.handle);
      if (current.source?.scope?.origin?.handle) handles.add(current.source.scope.origin.handle);
    } else if (current?.kind === "workspaces") {
      for (const bm of workspaceState.bookmarks)
        if (bm?.handle) handles.add(bm.handle);
    } else if (current?.kind === "page" && current.data?.items) {
      for (const item of current.data.items)
        (item.payload_status === "available" ? handles : metadataHandles).add(item.handle);
    }
    for(const slot of Object.values(pins)) {
      const item=observations.get(slot.id);
      if(!item)continue;
      collectComparisonHandles(item,handles,metadataHandles);
    }
    const all=[...[...handles].map(handle=>[handle,true]),...[...metadataHandles].filter(handle=>!handles.has(handle)).map(handle=>[handle,false])];
    for(let start=0;start<all.length||start===0;start+=201) {
      const batch=all.slice(start,start+201);
      await api({op:"check",handles:batch.filter(([,content])=>content).map(([handle])=>handle),metadata_handles:batch.filter(([,content])=>!content).map(([handle])=>handle)},false,accept);
    }
    return true;
  } catch (error) {
    if (error.silent || at !== epoch || !accept()) return false;
    if (pair?.attachment) {
      invalidate("This observation is no longer readable. Refresh explicitly.");
      return false;
    }
    throw error;
  }
}
async function refreshView() {
  const current = view;
  if (!current) return;
  const token = ++navigation;
  const accept = () => token === navigation && view === current;
  if (current.kind === "detail") {
    current.data = await api({
      op: "detail",
      handle: current.handle,
      field: current.field ?? "body",
    }, true, accept);
    scrubDOM(current.workspace);
    current.workspace = null;
    current.associations = null;
    current.associationsExtraTargets = [];
    render();
  } else if (current.kind === "graph") {
    await updateGraph(current,current.request);
  } else if (current.kind === "investigation") {
    current.data = await api({ op: "investigate", handle: current.handle }, true, accept);
    current.extraLinks = [];
    current.derivedContinuation = current.data.scope?.derived_continuation ?? null;
    current.dependentsContinuation = current.data.scope?.dependents_continuation ?? null;
    current.dependentsLoaded = (current.data.links ?? []).some(
      (l) => l.kind === "registered_dependency_to_dependents",
    );
    current.investigationReason = current.data.scope?.reason ?? null;
    current.workspace = null;
    render();
  } else if (current.kind === "actuation_receipts") {
    const req = {
      op: "actuation_receipts",
      limit: current.receiptsLimit ?? 50,
      ...(current.receiptsScope !== null && current.receiptsScope !== undefined
        ? { scope: current.receiptsScope }
        : {}),
      ...(current.receiptsOutcome ? { outcome: current.receiptsOutcome } : {}),
    };
    current.data = await api(req, true, accept);
    current.after = null;
    current.feedback = null;
    render();
  } else if (current.kind === "vector") {
    current.source=await api(current.handle?{op:"vectors",handle:current.handle}:{op:"catalog"},true,accept);
    if(!current.handle)updateDiscoveredScopes(current.source);
    current.data=current.lastRequest?await api(current.lastRequest,true,accept):current.source;
    current.workspace=null;render();
  } else if (current.kind === "lexical") {
    current.source = await api(current.handle
      ? { op: "indexed", handle: current.handle, offset: "0", limit: 4096 }
      : { op: "catalog" }, true, accept);
    current.declarations=current.handle?await api({op:"catalog"},true,accept):current.source;
    updateDiscoveredScopes(current.declarations);
    current.data = current.request.query.trim()
      ? await api({ op: "lexical", ...current.request }, true, accept)
      : current.source;
    current.workspace = null;
    render();
  } else if (current.kind === "page") {
    current.data = await api({
      op: current.sample ? "sample" : "page",
      class: current.className,
      filter: current.filter,
      after: current.after,
      ...(current.sample ? {} : { limit: 50 }),
    }, true, accept);
    render();
  } else if (current.kind === "metrics") {
    const scope = current.metricsScope ?? null;
    current.data = await api(scope !== null ? { op: "metrics", scope } : { op: "metrics" }, false, accept);
    render();
  } else if (current.kind === "health") {
    current.dpiData = null;
    await runIntegrityCheck(current, accept);
  } else if (current.kind === "distributions") {
    await runDistributions(current, accept);
  } else if (current.kind === "stored_fts") {
    await runStoredFts(current, "0", accept);
  } else await inventory(current.activeScope ?? activeScope);
}
function formatValidationSuffix(error) {
  const v = error?.details?.validation;
  if (!v || typeof v !== "object") return "";
  const isToken = (s) => typeof s === "string" && /^[a-z0-9_]{1,64}$/.test(s);
  if (!isToken(v.reason)) return "";
  const field = isToken(v.field) ? `${v.field}: ` : "";
  return ` · ${field}${v.reason}`;
}
function parseBoundedInt(raw, min, max, fallback, label) {
  const text = String(raw ?? "").trim();
  if (text === "") return { ok: true, value: fallback };
  if (!/^-?\d+$/.test(text)) {
    return { ok: false, message: `${label} must be an integer between ${min} and ${max}.` };
  }
  const parsed = Number(text);
  if (!Number.isSafeInteger(parsed) || parsed < min || parsed > max) {
    return { ok: false, message: `${label} must be an integer between ${min} and ${max}.` };
  }
  return { ok: true, value: parsed };
}
async function run(action) {
  const feedback = ++feedbackSerial;
  try {
    await action();
  } catch (error) {
    if (error.silent || feedback !== feedbackSerial) return;
    const messages = {
      initial_sidecar:
        "Attachment refused: a corrupt WAL, non-empty rollback journal, symlink sidecar, or non-empty WAL in a read-only directory exists. Preserve the database and sidecars; do not delete sidecars.",
      unsupported_encoding:
        "Attachment refused: this build reads UTF-8 database text only. The existing file was preserved.",
      unsupported_schema:
        "Attachment refused: schema differs from this compiled build. No migration was attempted.",
      missing_lock:
        "Attachment refused: database lock sidecar is inaccessible or not a regular file. Preserve the store and investigate.",
      locked: "Attachment refused: an exclusive database maintenance or bootstrap lock is held by another owner.",
      missing: "Select an existing database file.",
      empty: "Attachment refused: the selected file is empty.",
      startup_failed_effects_possible:
        "Engine startup failed after admission; qualified Engine effects may have occurred.",
      refused: "The active launch policy withholds this content.",
      unavailable: "The exact retained content is unavailable.",
      expired: "This reference or attachment expired. Select the database again.",
      busy: "The request queue is full. Retry after current work finishes.",
      cancelled: "Request cancelled; the session has expired.",
      not_json: "This stored value is text, rather than a supported structured value.",
      invalid_as_of:
        "Invalid snapshot parameter: specify either a non-negative integer write cursor or a signed integer commit time in milliseconds, not both.",
      unsupported_field: "The requested field is not supported for this record class.",
    };
    say(
      error.message === "unsupported_schema"
        ? `Attachment refused: observed schema ${error.details?.observed_schema ?? "unknown"}; supported schema ${error.details?.supported_schema ?? "unknown"}. No migration was attempted.`
        : (messages[error.message] ??
            `Operation did not complete (${/^[a-z_]+$/.test(error.message) ? error.message : "error"}${formatValidationSuffix(error)}).`),
    );
  }
}
function remember(current = view, focus = document.activeElement) {
  if (current) {
    current.returnFocus = focus;
    history.push(current);
    if (history.length > 10) {
      disposeView(history.shift());
      say("Earlier navigation context evicted.");
    }
  }
}
async function cancelRequest() {
  navigation++;
  epoch++;
  const response = await fetch("/api", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ ...pair, request: { op: "cancel" } }),
  });
  const data = await response.json();
  pair.attachment = null;
  forget();
  selector();
  say(
    data.status === "cancelled"
      ? "Cancellation acknowledged. The owned session is terminating."
      : "Cancellation failed.",
  );
}
function actions(parent) {
  const bar = el("div", null, { class: "actions" });
  bar.append(
    button(
      "Back",
      async () => {
        const departing=view,previous = history.pop();
        if (!previous) return;
        const token = ++navigation;
        view = previous;
        await validate(previous, () => token === navigation && view === previous);
        if (token !== navigation) return;
        const released=[departing?.data,departing?.source,departing?.native,departing?.associations].map(data=>data?.observation);
        disposeView(departing);
        for(const id of released)releasePinOnly(id);
        render();
        if (previous.returnFocus?.isConnected) previous.returnFocus.focus();
        else if(previous.returnFocusText)[...root.querySelectorAll("button")].find(b=>b.textContent===previous.returnFocusText)?.focus();
      },
      { disabled: history.length === 0 ? "disabled" : undefined },
    ),
  );
  if (history.length === 0) bar.firstChild.disabled = true;
  else bar.firstChild.removeAttribute("disabled");
  bar.append(
    button("Detach database", async () => {
      const token = ++navigation;
      epoch++;
      await api({ op: "detach" }, false, () => token === navigation);
      forget();
      selector();
      say("Detached. Owned database handles and workers released.");
    }),
    button("Cancel request", cancelRequest),
  );
  parent.append(bar);
}
function labelInput(label, value = "") {
  const node = el("label", label),
    input = el("input");
  input.value = value;
  node.append(input);
  return [node, input];
}
function selector() {
  clear();
  const panel = el("section", null, { class: "panel" });
  panel.append(el("h2", "Attach a local database"));
  panel.append(
    el(
      "p",
      "Inspector attaches via a read-only Engine session that coexists live with active writers (or immutable mode on read-only directories). Live Backup DB works alongside writers; offline Export Archive (v2) requires exclusive access. Preserve any existing WAL or journal.",
    ),
  );
  const [label, path] = labelInput("Database path", initialPath);
  panel.append(label);
  panel.append(
    el(
      "p",
      `Launch policy: inactive/history ${pair?.policy?.no_show_inactive ? "hidden" : "visible"}; retained erasure content ${pair?.policy?.show_erased ? "permitted if available" : "withheld"}; telemetry payloads ${pair?.policy?.show_payloads ? "permitted" : "withheld"}.`,
      { class: "muted" },
    ),
  );
  panel.append(
    button(
      "Attach database",
      async () => {
        initialPath = path.value;
        const token = ++navigation;
        await api({ op: "attach", path: path.value }, true, () => token === navigation);
        await inventory();
      },
      { class: "primary" },
    ),
  );
  panel.append(button("Cancel request", cancelRequest));
  root.append(panel);
  view = null;
}
async function inventory(scopeOverride = undefined) {
  if (scopeOverride !== undefined) activeScope = scopeOverride;
  const token = ++navigation;
  const request = activeScope !== null ? { op: "catalog", scope: activeScope } : { op: "catalog" };
  const data = await api(request, true, () => token === navigation);
  updateDiscoveredScopes(data);
  view = { kind: "inventory", data, activeScope };
  render();
}
async function openMetrics(scopeOverride = undefined, pushHistory = true) {
  const current = view, focus = document.activeElement, token = ++navigation;
  const targetScope = scopeOverride !== undefined ? scopeOverride : activeScope;
  const request = targetScope !== null ? { op: "metrics", scope: targetScope } : { op: "metrics" };
  const data = await api(request, false, () => token === navigation);
  if (pushHistory && current && current.kind !== "metrics") remember(current, focus);
  view = { kind: "metrics", data, metricsScope: targetScope };
  render();
}
function metricsList(parent, pairs) {
  const dl = el("dl");
  for (const [label, value, testId] of pairs) {
    dl.append(el("dt", label), el("dd", value, testId ? { "data-testid": testId } : {}));
  }
  parent.append(dl);
}
function renderMetrics() {
  const current = view, { panel } = shell();
  const data = current.data;
  panel.append(el("h2", "Telemetry"));
  const controls = el("div", null, { class: "actions" });
  controls.append(button("Refresh telemetry", () => openMetrics(current.metricsScope, false)));
  panel.append(controls);

  if (isMultiScope() || current.metricsScope !== null) {
    const scopeBox = el("div", null, { class: "scope-switcher" });
    const scopeLabelEl = el("label", "Telemetry scope");
    const select = buildScopeSelect("Telemetry scope", current.metricsScope, true);
    select.addEventListener("change", () =>
      run(() => openMetrics(decodeScopeOption(select.value), false)),
    );
    scopeLabelEl.append(select);
    scopeBox.append(scopeLabelEl);
    panel.append(scopeBox);
  } else {
    panel.append(el("p", `Active scope: ${scopeLabel(data.scope?.engine_scope ?? "")}`, { class: "muted" }));
  }

  panel.append(
    el(
      "p",
      "Counters and histograms are per-engine-handle in-process values (reset on attach or scope switch). Storage, WAL, and erasure gauges are live on-disk gauges (redacted when scoped per D01). Read-only observation only.",
      { class: "metrics-banner", role: "note" },
    ),
  );

  const grid = el("div", null, { class: "metrics-grid" });
  const es = data.engine_status ?? {};
  const statusCard = el("section", null, { class: "metrics-card", "aria-label": "Engine status and WAL" });
  statusCard.append(el("h3", "Engine status & WAL"));
  const wal = formatWalHealth(es);
  metricsList(statusCard, [
    ["Posture", formatPosture(es)],
    ["Read-only", String(Boolean(es.is_readonly))],
    ["Immutable", String(Boolean(es.immutable))],
    ["WAL sidecar", wal.summary],
    ["WAL growth warning", String(Boolean(es.wal_growth_warning))],
  ]);
  if (wal.warning && wal.warningText) {
    statusCard.append(el("p", wal.warningText, { class: "warning", role: "alert" }));
  }
  grid.append(statusCard);

  const sg = data.storage_gauges ?? {};
  const gaugesAvail = data.scope?.storage_gauges_available === true;
  const gaugeVal = (v, isBytes = false) => {
    if (!gaugesAvail || v === null) return "Redacted (scoped session — D01)";
    if (v === undefined) return "unavailable";
    return isBytes ? `${formatBytes(v)} (${v} B)` : String(v);
  };
  const storageCard = el("section", null, { class: "metrics-card", "aria-label": "Storage and projection gauges" });
  storageCard.append(el("h3", "Storage & projection gauges"));
  metricsList(storageCard, [
    ["Storage gauges available", String(gaugesAvail)],
    ["Database size", gaugeVal(sg.db_bytes, true)],
    ["Page count", gaugeVal(sg.page_count)],
    ["Freelist count", gaugeVal(sg.freelist_count)],
    ["Page size", gaugeVal(sg.page_size, true)],
    ["Fragmentation ratio", gaugeVal(sg.fragmentation_ratio)],
    ["Projection lag rows", gaugeVal(sg.projection_lag_rows)],
    ["Owed physical erasures", gaugeVal(sg.owed_physical_erasures_count)],
    ["Erasure incomplete by stage", JSON.stringify(sg.erasure_incomplete_by_stage ?? {})],
  ]);
  grid.append(storageCard);

  const vcMetrics = formatVectorChunks(data.vector_chunks);
  const vectorCard = el("section", null, {
    class: "metrics-card",
    "aria-label": "Vector retention and chunk hygiene",
    "data-testid": "telemetry-vector-hygiene",
  });
  vectorCard.append(el("h3", "Vector retention & chunk hygiene"));
  metricsList(vectorCard, [
    ["Vector retention", formatVectorRetention(data.vector_retention), "telemetry-vector-retention"],
    ["Chunks with active heads", vcMetrics.chunksRatio, "telemetry-vector-chunks-ratio"],
    ["Live vectors", vcMetrics.liveVectors, "telemetry-live-vectors"],
    ["Active head vectors", vcMetrics.activeHeadVectors, "telemetry-active-head-vectors"],
    ["Non-active live vectors", vcMetrics.nonActiveLiveVectors, "telemetry-non-active-live-vectors"],
    ["Dead slots", vcMetrics.deadSlots, "telemetry-dead-slots"],
  ]);
  grid.append(vectorCard);

  const qd = data.queues_and_devices ?? {};
  const queueCard = el("section", null, { class: "metrics-card", "aria-label": "Queues and model devices" });
  queueCard.append(el("h3", "Queues & model devices"));
  metricsList(queueCard, [
    ["Projection queue depth", formatMetricsCounter(qd.projection_queue_depth)],
    ["Projection commit failures", formatMetricsCounter(qd.projection_commit_failures)],
    ["Embed dispatch queue / active", `${formatMetricsCounter(qd.embed_dispatch_queue_depth)} / ${formatMetricsCounter(qd.embed_dispatch_active)}`],
    ["Overloaded rejections", formatMetricsCounter(qd.overloaded_rejections)],
    ["Reader pool busy count", formatMetricsCounter(qd.reader_pool_busy_count)],
    ["WAL checkpoint busy count", formatMetricsCounter(qd.wal_checkpoint_busy_count)],
    ["Incremental vacuum reclaimed", formatMetricsCounter(qd.incremental_vacuum_pages_reclaimed)],
    ["Dropped events", formatMetricsCounter(qd.dropped_events)],
    ["Mean / CLS / Reranker devices", `${qd.mean_device ?? "unloaded"} / ${qd.cls_device ?? "unloaded"} / ${qd.reranker_device ?? "unloaded"}`],
    ["Models loaded bitmap", formatMetricsCounter(qd.models_loaded_bitmap)],
    ["Tegra pool used / reserved", `${qd.tegra_pool_used_bytes == null ? "n/a" : formatBytes(qd.tegra_pool_used_bytes)} / ${qd.tegra_pool_reserved_bytes == null ? "n/a" : formatBytes(qd.tegra_pool_reserved_bytes)}`],
    ["CUDA pool exhausted / lost", `${formatMetricsCounter(qd.cuda_pool_exhausted_count)} / ${formatMetricsCounter(qd.cuda_context_lost_count)}`],
  ]);
  grid.append(queueCard);

  const ctr = data.counters ?? {};
  const counterCard = el("section", null, { class: "metrics-card", "aria-label": "In-process counters" });
  counterCard.append(el("h3", "In-process counters"));
  metricsList(counterCard, [
    ["Queries", formatMetricsCounter(ctr.queries)],
    ["Writes / write rows", `${formatMetricsCounter(ctr.writes)} / ${formatMetricsCounter(ctr.write_rows)}`],
    ["Admin ops", formatMetricsCounter(ctr.admin_ops)],
    ["Cache hit / miss", `${formatMetricsCounter(ctr.cache_hit)} / ${formatMetricsCounter(ctr.cache_miss)}`],
    ["Soft / rerank fallbacks", `${formatMetricsCounter(ctr.soft_fallback_count)} / ${formatMetricsCounter(ctr.rerank_fallback_count)}`],
    ["Frozen read drift count", formatMetricsCounter(ctr.frozen_read_state_drifted_count)],
    ["Actuation idempotent replays", formatMetricsCounter(ctr.actuation_idempotent_replay_count)],
    ["Errors by code", JSON.stringify(ctr.errors_by_code ?? {})],
    ["Degradations by reason", JSON.stringify(ctr.degradations_by_reason ?? {})],
  ]);
  grid.append(counterCard);
  panel.append(grid);

  const histSection = el("section", null, { class: "metrics-histograms", "aria-label": "Latency histograms" });
  histSection.append(el("h3", "Latency histograms (in-process, microseconds)"));
  const hs = data.histograms ?? {};
  metricsList(histSection, [
    ["write_commit", formatHistogramSummary(hs.write_commit)],
    ["writer_lock_wait", formatHistogramSummary(hs.writer_lock_wait)],
    ["embed_dispatch_wait", formatHistogramSummary(hs.embed_dispatch_wait)],
    ["reader_pool_wait", formatHistogramSummary(hs.reader_pool_wait)],
  ]);
  panel.append(histSection);

  exactEvidence(
    panel,
    "Raw telemetry JSON",
    el("pre", JSON.stringify(data, null, 2), { class: "metrics-context raw-evidence" }),
  );
}
function observationSummary(parent,data,submitted={}) {
  const request=data.request??observations.get(data.observation)?.request??submitted;
  const section=el("section",null,{class:"observation-summary","aria-label":"Observation summary"});section.append(el("h3","Observation summary"));
  const short=value=>{const text=typeof value==="string"?value:JSON.stringify(value??"unknown");return text.length>220?text.slice(0,220)+"… (full value in exact evidence)":text;};
  const add=(name,value)=>section.append(el("p",`${name}: ${short(value)}`));
  const timed=context=>{const raw=context?.read_started_epoch_ms;return raw?`${epochUTC(raw,"milliseconds")??"UTC unavailable"} · exact epoch milliseconds ${raw}`:"unknown (no time supplied)";};
  add("Method",data.query_context?.route??data.scope?.route??request.route??request.op??"unknown");
  if(request.table)add("FTS shadow table",request.table);
  if(request.lifecycle)add("Lifecycle filter",request.lifecycle);
  if(request.checks)add("Integrity checks",Array.isArray(request.checks)?request.checks.join(", "):String(request.checks));
  if(request.full!==undefined)add("Full integrity scan",String(request.full));
  if(request.property_key)add("Property key",request.property_key);
  if(request.shortlist_k!==undefined)add("Binary shortlist K",request.shortlist_k);
  if(request.query!==undefined)add("Observed query",request.query);
  if(request.property)add("Property",request.property);
  if(data.seed)add("Seed",data.seed.origin?.record?.logical_id??data.seed.logical_id??data.seed.vector_rowid??data.seed.key??"exact seed in evidence");
  add("Filters",request.filter??"not supplied by this route");add("View",request.view??"not supplied by this route");
  if(request.collapse)add("Collapse",`${request.collapse.collapse_by} (max ${request.collapse.max_per_group ?? 1}/group)`);
  const groupingText=formatGroupingSummary(data.query_context?.grouping);
  if(groupingText)add("Grouping",groupingText);
  const sfText=formatSoftFallback(data.query_context?.soft_fallback);
  if(sfText)add("Soft fallback",sfText);
  if(request.graph_options)add("Graph options",request.graph_options);
  if(Array.isArray(data.query_context?.hints))add("Hints",`${data.query_context.hints.length} emitted`);
  add("Result limit",data.scope?.limit??request.limit??"unknown");
  add("Metric / direction",`${data.scope?.metric??data.scope?.score_family??"not supplied"} / ${data.scope?.direction??data.scope?.score_direction??"not supplied"}`);
  const asOf=data.query_context?.as_of??data.scope?.as_of??data.request?.as_of;
  if(asOf){
    const label=asOf.mode==="write_cursor"
      ?`write_cursor ${asOf.requested_as_of_write_cursor} (resolved cursor ${asOf.resolved_as_of_write_cursor})`
      :asOf.mode==="epoch_ms"
        ?`epoch_ms ${asOf.requested_as_of_epoch_ms} (resolved cursor ${asOf.resolved_as_of_write_cursor})`
        :"current";
    add("Snapshot (as_of)",label);
  }
  if(data.query_context)add("Native retrieval time",timed(data.query_context));
  add(data.query_context?"Later policy/origin read":"Inspection read time",timed(data.context));
  add("Read source",data.context?.route??"unknown");
  add("Outcome",`${data.status??"unknown"}${data.scope?.reason?" · "+data.scope.reason:""}`);
  parent.append(section);return section;
}
function exactEvidence(parent,label,node) {
  const details=el("details",null,{class:"exact-evidence"});details.append(el("summary",label),node);parent.append(details);return details;
}
function boundEvidence(parent) {
  for(const node of parent.querySelectorAll("pre.query-context,pre.indexed-context,pre.chunk-context,pre.vector-context,pre.serving-context,pre.graph-context,pre.investigation-context,pre.native-graph-context"))node.classList.add("raw-evidence");
}
function scope(parent, data) {
  if(!parent.querySelector(".observation-summary"))observationSummary(parent,data);
  parent.append(el("pre",JSON.stringify({status:data.status,scope:data.scope,observation:data.context},null,2),{class:"scope raw-evidence","aria-label":"Exact scope and read context"}));
  boundEvidence(parent);
}
function metadata(parent, record, current = null) {
  const dl = el("dl");
  for (const [key, value] of Object.entries(record)) {
    if (
      key === "handle" || key === "display_preview" ||
      key === "properties" || key === "properties_status" ||
      key.endsWith("_bytes") ||
      key.endsWith("_storage") ||
      key.endsWith("_representation")
    )
      continue;
    const dd = el("dd");
    if (value === null)
      dd.append(el("span", key === "revision_id" ? "No recorded revision evidence" : "SQL NULL"));
    else if (value === "") dd.append(el("span", "Empty string"));
    else dd.append(el("span", typeof value === "object" ? JSON.stringify(value) : String(value)));
    if (record[key + "_bytes"] !== undefined && record[key + "_bytes"] !== null) {
      const shown = new TextEncoder().encode(String(value ?? "")).length,
        total = Number(record[key + "_bytes"]);
      if (shown < total)
        dd.append(
          el("p", `Preview: ${shown} of ${total} stored bytes; open or copy the full field.`, {
            class: "muted",
          }),
        );
    }
    const utc=typeof value==="string"&&(key.endsWith("_epoch_s")||["valid_from","valid_until","t_valid","t_invalid"].includes(key))?epochUTC(value):key.endsWith("_epoch_ms")?epochUTC(value,"milliseconds"):null;
    if(utc)dd.append(el("p",`UTC: ${utc}`,{class:"time-readable"}));
    if (record[key + "_representation"])
      dd.append(el("p", record[key + "_representation"], { class: "muted" }));
    if (
      current &&
      (record[key + "_storage"] !== undefined ||
        (key === "revision_id" && value !== null) ||
        (key === "entry_id" && record.class === "log"))
    ) {
      dd.append(
        button(`Open full ${key}`, () => openField(current, key)),
        button(`Copy full ${key}`, () => copyField(current.handle, key)),
      );
    }
    dl.append(el("dt", key.replaceAll("_", " ")), dd);
  }
  parent.append(dl);
}
async function openDetail(handle, field = "body") {
  const current = view, focus = document.activeElement, token = ++navigation;
  const data = await api({ op: "detail", handle, field }, true, () => token === navigation);
  remember(current, focus);
  view = { kind: "detail", data, handle, field };
  render();
}
async function openField(current, field) {
  await openDetail(current.handle, field);
}

function render() {
  if(view?.kind!=="comparison")clearComparison();
  clear();
  if(view?.kind==="comparison"){renderComparison();return;}
  if (
    view?.data?.evicted ||
    view?.dpiData?.evicted ||
    (!view?.data &&
      !["actuation_receipts", "health", "distributions", "stored_fts", "workspaces"].includes(
        view?.kind,
      )) ||
    (view?.source?.evicted && !["lexical", "vector"].includes(view.kind))
  ) {
    const panel = el("section", null, { class: "panel" });
    actions(panel);
    panel.append(
      el("p", "Observation evicted or invalidated. Refresh explicitly to read again."),
      button("Refresh this view", refreshView),
    );
    if(view?.queryFeedback)panel.append(el("div",view.queryFeedback,{role:"status","aria-label":"Lexical query feedback"}));
    if (view?.context)
      panel.append(
        el("h3", "Previous observation context"),
        el("pre", JSON.stringify(view.context, null, 2), { class: "previous-context" }),
      );
    root.append(panel);
    return;
  }
  if (view.kind === "inventory") renderInventory();
  else if (view.kind === "page") renderPage();
  else if (view.kind === "detail") renderDetail();
  else if (view.kind === "projection") renderProjection();
  else if (view.kind === "lexical") renderLexical();
  else if (view.kind === "vector") renderVector();
  else if (view.kind === "graph") renderGraph();
  else if (view.kind === "graph_evidence") renderFrozenGraph();
  else if (view.kind === "investigation") renderInvestigation();
  else if (view.kind === "metrics") renderMetrics();
  else if (view.kind === "actuation_receipts") renderActuationReceipts();
  else if (view.kind === "health") renderHealth();
  else if (view.kind === "distributions") renderDistributions();
  else if (view.kind === "stored_fts") renderStoredFtsHistory();
  else if (view.kind === "workspaces") renderWorkspaces();
  for(const control of root.querySelectorAll("[data-pin-side]"))control.textContent=`${pins[control.dataset.pinSide].id?"Replace":"Pin"} ${control.dataset.pinPrefix}${control.dataset.pinSide}`;
}
function shell() {
  const layout = el("div", null, { class: "layout" }),
    nav = el("nav", null, { "aria-label": "Database structures", class: "panel" }),
    panel = el("section", null, { class: "panel" }),
    scoped = () => (activeScope !== null ? { scope: activeScope } : {});
  nav.append(
    button("Database inventory", () => inventory()),
    button("Telemetry", () => openMetrics()),
    button("Health & anomalies", () => openHealth()),
    button("Distributions", () => openDistributions()),
    button("Actuation receipts", () => openActuationReceipts()),
    button("Canonical nodes", () => page("node", scoped())),
    button("Canonical edges", () => page("edge", scoped())),
    button("Operational current values", () => page("current", scoped())),
    button("Retained mutation entries", () => page("log", scoped())),
  );
  nav.append(el("h3", "Retrieval views"));
  nav.append(button("Text retrieval", () => openLexical()));
  nav.append(button("Stored FTS history", () => openStoredFtsHistory()));
  nav.append(button("Vector inspection",()=>openVectors()));
  nav.append(el("p","Stored graph and history: open a canonical record.",{class:"muted"}));
  nav.append(button("Compare observations",openComparison));
  nav.append(button("Workspaces", () => openWorkspaces()));
  for(const side of ["A","B"])if(pins[side].id)nav.append(button(`Unpin ${side}`,()=>unpin(side)));
  layout.append(nav, panel);
  root.append(layout);
  actions(panel);
  return { nav, panel };
}
function maintenanceErrorMessage(code) {
  const map = {
    invalid_destination:
      "Invalid destination path (must be an absolute path with an existing parent directory, no symlinks or '..' traversal, and matching .tar extension for TAR format).",
    destination_unavailable:
      "Destination or companion file already exists (refusing to overwrite).",
    queued_erasure_pending:
      "Refused: pending or queued erasure obligations exist on this database.",
    refused: "Refused by active launch disclosure policy.",
    locked: "Database lock is held by another owner.",
    backup_failed: "Database backup failed.",
    export_failed: "Export failed.",
    database_mismatch: "Workspace file belongs to a different database identity.",
    invalid_workspace: "Workspace file is invalid, malformed, or violates schema/query rules.",
    unsupported_schema: "Workspace schema version does not match this Inspector release.",
    budget_exhausted: "Workspace or export size/work budget was exceeded.",
    reference_expired: "One or more referenced handles expired; refresh and retry.",
    unsupported_constraint: "Operation constraint is unsupported for the selected record class.",
    attachment_expired: "Database attachment expired. Select the database again.",
  };
  return (
    map[code] ??
    `Operation did not complete (${/^[a-z_]+$/.test(String(code)) ? code : "error"}).`
  );
}
function renderActionResult(container, kind, state) {
  container.replaceChildren();
  if (state.error) {
    container.append(el("p", state.error, { class: "action-error" }));
    return;
  }
  if (!state.result) return;
  const r = state.result;
  const box = el("div", null, { class: "action-ok" });
  const dl = el("dl");
  if (kind === "backup") {
    box.append(el("p", `Backup complete (schema ${r.schema_version}).`));
    dl.append(
      el("dt", "Path"),
      el("dd", r.path),
      el("dt", "SHA-256 sidecar"),
      el("dd", r.sha256_path),
      el("dt", "SHA-256"),
      el("dd", r.sha256),
      el("dt", "Bytes"),
      el("dd", String(r.bytes)),
      el("dt", "Schema version"),
      el("dd", String(r.schema_version)),
    );
    box.append(dl);
    const copyBtn = el("button", "Copy SHA-256", { type: "button" });
    copyBtn.addEventListener("click", () => {
      if (navigator.clipboard?.writeText) {
        navigator.clipboard
          .writeText(String(r.sha256))
          .then(() => say("Backup SHA-256 copied."))
          .catch(() => say("Clipboard copy unavailable."));
      } else {
        say("Clipboard copy unavailable.");
      }
    });
    box.append(copyBtn);
  } else {
    box.append(el("p", `Export complete (${r.format}, ${r.archive_format}).`));
    dl.append(
      el("dt", "Output path"),
      el("dd", r.out_path),
      el("dt", "Format"),
      el("dd", r.format),
      el("dt", "Manifest SHA-256"),
      el("dd", r.manifest_sha256),
      el("dt", "Total rows"),
      el("dd", String(r.total_rows)),
      el("dt", "Include vectors"),
      el("dd", String(r.include_vectors)),
      el("dt", "Vectors exported"),
      el("dd", String(r.vectors_exported)),
    );
    box.append(dl);
    const copyBtn = el("button", "Copy manifest SHA-256", { type: "button" });
    copyBtn.addEventListener("click", () => {
      if (navigator.clipboard?.writeText) {
        navigator.clipboard
          .writeText(String(r.manifest_sha256))
          .then(() => say("Manifest SHA-256 copied."))
          .catch(() => say("Clipboard copy unavailable."));
      } else {
        say("Clipboard copy unavailable.");
      }
    });
    box.append(copyBtn);
  }
  container.append(box);
}
function renderDatabaseActions(panel) {
  const section = el("section", null, {
    class: "database-actions",
    "aria-label": "Database actions",
  });
  section.append(el("h3", "Database actions"));
  const grid = el("div", null, { class: "database-action-grid" });

  // 1. Backup DB form
  const backupForm = el("form", null, {
    class: "database-action-card",
    "aria-label": "Backup database",
  });
  backupForm.append(el("h4", "Backup DB"));
  const [backupLabel, backupInput] = labelInput(
    "Backup destination path",
    maintenanceState.backup.destination,
  );
  backupInput.placeholder = "/path/to/backup.db";
  backupInput.addEventListener("input", () => {
    maintenanceState.backup.destination = backupInput.value;
  });
  const backupSubmit = el("button", maintenanceState.backup.busy ? "Backing up…" : "Backup DB", {
    type: "submit",
    class: "primary",
  });
  backupSubmit.disabled = maintenanceState.backup.busy;
  const backupStatus = el("div", null, {
    class: "action-result",
    role: "status",
    "aria-label": "Backup result",
    "aria-live": "polite",
  });
  renderActionResult(backupStatus, "backup", maintenanceState.backup);
  backupForm.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (maintenanceState.backup.busy) return;
    const at = epoch;
    maintenanceState.backup.destination = backupInput.value.trim();
    maintenanceState.backup.busy = true;
    maintenanceState.backup.error = null;
    backupSubmit.disabled = true;
    backupSubmit.textContent = "Backing up…";
    try {
      const res = await api(
        { op: "database_backup", destination: maintenanceState.backup.destination },
        false,
      );
      if (at === epoch) {
        maintenanceState.backup.result = res;
        maintenanceState.backup.error = null;
      }
    } catch (err) {
      if (!err.silent) {
        const msg = maintenanceErrorMessage(err.message);
        if (at !== epoch) {
          say(msg);
        } else {
          maintenanceState.backup.result = null;
          maintenanceState.backup.error = msg;
        }
      }
    } finally {
      if (at === epoch) {
        maintenanceState.backup.busy = false;
        if (backupStatus.isConnected) {
          backupSubmit.disabled = false;
          backupSubmit.textContent = "Backup DB";
          renderActionResult(backupStatus, "backup", maintenanceState.backup);
        } else if (view?.kind === "inventory") {
          render();
        }
      }
    }
  });
  backupForm.append(backupLabel, backupSubmit, backupStatus);

  // 2. Export Archive (v2) form
  const exportForm = el("form", null, {
    class: "database-action-card",
    "aria-label": "Export logical archive",
  });
  exportForm.append(el("h4", "Export Archive (v2)"));
  const [exportLabel, exportInput] = labelInput(
    "Export destination path",
    maintenanceState.export.destination,
  );
  exportInput.placeholder = "/path/to/export-dir or /path/to/export.tar";
  exportInput.addEventListener("input", () => {
    maintenanceState.export.destination = exportInput.value;
  });
  const formatLabel = el("label", "Export format");
  const formatSelect = el("select", null, { "aria-label": "Export format" });
  formatSelect.append(
    el("option", "Directory (dir)", { value: "dir" }),
    el("option", "TAR archive (.tar)", { value: "tar" }),
  );
  formatSelect.value = maintenanceState.export.format;
  formatSelect.addEventListener("change", () => {
    maintenanceState.export.format = formatSelect.value;
  });
  formatLabel.append(formatSelect);

  const vecLabel = el("label", null, { class: "checkbox-row" });
  const vecBox = el("input", null, { type: "checkbox", "aria-label": "Include vectors" });
  vecBox.checked = maintenanceState.export.include_vectors;
  vecBox.addEventListener("change", () => {
    maintenanceState.export.include_vectors = vecBox.checked;
  });
  vecLabel.append(vecBox, document.createTextNode("Include vectors"));

  const auditPermitted = Boolean(pair?.policy?.show_erased);
  const auditLabel = el("label", null, { class: "checkbox-row" });
  const auditBox = el("input", null, { type: "checkbox", "aria-label": "Include audit" });
  auditBox.disabled = !auditPermitted;
  auditBox.checked = auditPermitted && maintenanceState.export.include_audit;
  auditBox.addEventListener("change", () => {
    maintenanceState.export.include_audit = auditBox.checked;
  });
  auditLabel.append(auditBox, document.createTextNode("Include audit"));

  const exportSubmit = el(
    "button",
    maintenanceState.export.busy ? "Exporting…" : "Export Archive (v2)",
    { type: "submit", class: "primary" },
  );
  exportSubmit.disabled = maintenanceState.export.busy;
  const exportStatus = el("div", null, {
    class: "action-result",
    role: "status",
    "aria-label": "Export result",
    "aria-live": "polite",
  });
  renderActionResult(exportStatus, "export", maintenanceState.export);
  exportForm.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (maintenanceState.export.busy) return;
    const at = epoch;
    maintenanceState.export.destination = exportInput.value.trim();
    maintenanceState.export.format = formatSelect.value;
    maintenanceState.export.include_vectors = vecBox.checked;
    maintenanceState.export.include_audit = auditPermitted && auditBox.checked;
    maintenanceState.export.busy = true;
    maintenanceState.export.error = null;
    exportSubmit.disabled = true;
    exportSubmit.textContent = "Exporting…";
    try {
      const res = await api(
        {
          op: "database_export",
          destination: maintenanceState.export.destination,
          format: maintenanceState.export.format,
          include_vectors: maintenanceState.export.include_vectors,
          include_audit: maintenanceState.export.include_audit,
        },
        false,
      );
      if (at === epoch) {
        maintenanceState.export.result = res;
        maintenanceState.export.error = null;
      }
    } catch (err) {
      if (!err.silent) {
        const msg = maintenanceErrorMessage(err.message);
        if (at !== epoch) {
          say(msg);
        } else {
          maintenanceState.export.result = null;
          maintenanceState.export.error = msg;
        }
      }
    } finally {
      if (at === epoch) {
        maintenanceState.export.busy = false;
        if (exportStatus.isConnected) {
          exportSubmit.disabled = false;
          exportSubmit.textContent = "Export Archive (v2)";
          renderActionResult(exportStatus, "export", maintenanceState.export);
        } else if (view?.kind === "inventory") {
          render();
        }
      }
    }
  });
  exportForm.append(exportLabel, formatLabel, vecLabel, auditLabel);
  if (!auditPermitted) {
    exportForm.append(el("p", "Requires --show-erased launch policy.", { class: "muted" }));
  }
  exportForm.append(exportSubmit, exportStatus);

  grid.append(backupForm, exportForm);
  section.append(grid);
  panel.append(section);
}
function renderInventory() {
  const data = view.data,
    { nav, panel } = shell();
  updateDiscoveredScopes(data);
  panel.append(el("h2", "Database inventory"));
  if (isMultiScope() || activeScope !== null) {
    const switcherSection = el("section", null, {
      class: "scope-switcher",
      "aria-label": "Scope switcher",
    });
    const scopeField = el("label", "Active scope");
    const scopeSelect = buildScopeSelect("Active scope", activeScope, false);
    scopeSelect.addEventListener("change", () =>
      run(() => inventory(decodeScopeOption(scopeSelect.value))),
    );
    scopeField.append(scopeSelect);
    switcherSection.append(scopeField);
    if (discoveredScopes.length) {
      const list = el("ul", null, { class: "scope-summary-list muted" });
      for (const entry of discoveredScopes) {
        list.append(
          el(
            "li",
            `${scopeLabel(entry.scope)}: ${entry.total} visible (${entry.node} nodes, ${entry.edge} edges, ${entry.current} current, ${entry.log} log)`,
          ),
        );
      }
      switcherSection.append(list);
    }
    panel.append(switcherSection);
  }
  const healthSection = el("section", null, {
    class: "wal-health",
    "aria-label": "Read-only posture and WAL health",
  });
  healthSection.append(el("h3", "Read-only posture & WAL health"));
  const posture = formatPosture(data.database);
  const walHealth = formatWalHealth(data.database);
  const healthList = el("dl");
  healthList.append(
    el("dt", "Attachment posture"),
    el("dd", posture),
    el("dt", "WAL health"),
    el("dd", walHealth.summary),
  );
  healthSection.append(healthList);
  if (walHealth.warning && walHealth.warningText) {
    healthSection.append(el("p", walHealth.warningText, { class: "warning", role: "alert" }));
  }
  panel.append(healthSection);
  const vcInv = formatVectorChunks(data.database?.vector_chunks);
  const vectorSection = el("section", null, {
    class: "vector-hygiene",
    "aria-label": "Vector retention and chunk hygiene",
    "data-testid": "inventory-vector-hygiene",
  });
  vectorSection.append(el("h3", "Vector retention & chunk hygiene"));
  metricsList(vectorSection, [
    ["Vector retention", formatVectorRetention(data.database?.vector_retention), "inventory-vector-retention"],
    ["Chunks with active heads", vcInv.chunksRatio, "inventory-vector-chunks-ratio"],
    ["Active head vectors", vcInv.activeHeadVectors, "inventory-active-head-vectors"],
    ["Non-active live vectors", vcInv.nonActiveLiveVectors, "inventory-non-active-live-vectors"],
    ["Dead slots", vcInv.deadSlots, "inventory-dead-slots"],
  ]);
  panel.append(vectorSection);
  metadata(panel, data.database);
  const counts = el("dl");
  for (const [k, v] of Object.entries(data.counts)) {
    const unit =
      k === "current"
        ? "current values"
        : k === "log"
          ? "retained mutation entries"
          : k === "projection"
            ? "materialized attribute entries"
            : k === "commit_timestamps"
              ? "commit timestamp entries"
              : "canonical revisions";
    const category={current:"Operational",log:"Operational",projection:"Projection",commit_timestamps:"History",node:"Node",edge:"Edge"}[k]??k;
    const extra=k==="projection"&&v.property_value_entries!==undefined?`; property value entries: ${v.property_value_entries}`:"";
    counts.append(
      el("dt", `${category} ${unit}`),
      el(
        "dd",
        `${v.revisions ?? v.values ?? v.entries ?? v.attribute_entries} (${v.exact ? "exact" : "partial"}); logical identities: ${v.logical_identities ?? "not applicable / unknown"}${extra}`,
      ),
    );
  }
  panel.append(counts);
  renderDatabaseActions(panel);
  panel.append(el("h3", "Operational collections"));
  for (const c of data.collections) {
    const label = `Collection ${c.name} (${c.mode})`;
    const b = button(label, () =>
      page(c.mode === "latest_state" ? "current" : "log", {
        collection: c.name,
        ...(activeScope !== null ? { scope: activeScope } : {}),
      }),
    );
    b.disabled = c.name_complete === false;
    panel.append(
      b,
      el("p", c.engine_owned ? "Engine-owned bookkeeping" : "Registered operational data", {
        class: "muted",
      }),
    );
    const navigation = button(label, () =>
      page(c.mode === "latest_state" ? "current" : "log", {
        collection: c.name,
        ...(activeScope !== null ? { scope: activeScope } : {}),
      }),
    );
    navigation.disabled = c.name_complete === false;
    nav.append(navigation);
    if (c.name_complete === false)
      panel.append(
        el("p", "Collection name is a bounded preview; exact lookup is unavailable.", {
          class: "muted",
        }),
      );
  }
  panel.append(el("h3", "Projection declarations"));
  if (!data.projections.length)
    panel.append(
      el(
        "p",
        data.scope.projections_complete
          ? "No projection declarations configured."
          : "Projection declarations were not fully enumerated; this response does not prove none are configured.",
      ),
    );
  for (const p of data.projections)
    panel.append(
      button(`Projection ${p.name}`, () => {
        navigation++;
        remember();
        view = { kind: "projection", data: p, source: data };
        render();
      }),
    );
  panel.append(el("h3", "Scoped kind and collection counts"));
  metadata(panel, data.groups);
  scope(panel, data);
  bind(data, () => {
    if (view?.data === data) view.data = null;
  });
}
function renderProjection() {
  const { panel } = shell();
  panel.append(el("h2", "Projection declaration"));
  metadata(panel, view.data);
  panel.append(
    el(
      "p",
      "Stored scalar attribute materialization does not prove body-field absence or vector readiness. Declarations and observed materialization are separate.",
    ),
  );
  if (view.data.entity_class === "edge")
    panel.append(
      el(
        "p",
        "Edge property declarations materialize into canonical property values; inspect canonical edges to review per-edge values.",
      ),
    );
  else if (view.data.name_complete !== false)
    panel.append(
      button("Browse verified attribute origins", () =>
        page("node", {
          attribute: view.data.name,
          ...(activeScope !== null ? { scope: activeScope } : {}),
        }),
      ),
    );
  else
    panel.append(
      el(
        "p",
        "Declaration name is a bounded preview. Exact origin lookup is unavailable from a truncated name.",
      ),
    );
}
async function page(className, filter, after = "0", sample = false, limit = 50) {
  const current = view, focus = document.activeElement, token = ++navigation;
  const data = await api({
    op: sample ? "sample" : "page",
    class: className,
    filter,
    after,
    ...(sample ? {} : { limit }),
  }, true, () => token === navigation);
  remember(current, focus);
  view = { kind: "page", data, className, filter, after, sample, limit, selected: null };
  render();
}
function renderPage() {
  const current = view,
    { panel } = shell();
  scrubDOM(current.workspace);current.workspace=panel;
  pinControls(panel,current,current.data);
  panel.append(
    el(
      "h2",
      current.sample
        ? `${current.className} observed-field sample`
        : `${current.className} records`,
    ),
    button("Sample observed fields", () => page(current.className, current.filter, "0", true)),
  );
  if (current.sample)
    panel.append(
      el(
        "p",
        "Deterministic first matching retained records. Observed content fields do not prove field absence or registered schema.",
      ),
    );
  const filters = el("form", null, { class: "filters" });
  const supported = [
    "identity",
    ...(current.className === "node"
      ? ["kind", "role", "source", "attribute"]
      : current.className === "edge"
        ? ["kind", "source"]
        : []),
  ];
  const inputs = {};
  let scopeSelect = null;
  if (isMultiScope() || current.filter.scope !== undefined) {
    const scopeField = el("label", "Scope filter");
    scopeSelect = buildScopeSelect("Scope filter", current.filter.scope ?? null, false);
    scopeField.append(scopeSelect);
    filters.append(scopeField);
  }
  let stateSelect = null;
  if (current.className === "node") {
    const stateField = el("label", "Lifecycle state filter");
    stateSelect = el("select", null, { "aria-label": "Lifecycle state filter" });
    for (const [val, labelText] of [
      ["", "All lifecycle states"],
      ["active", "active"],
      ["pending", "pending"],
      ["deleted", "deleted"],
    ]) {
      stateSelect.append(el("option", labelText, { value: val }));
    }
    stateSelect.value = current.filter.state ?? "";
    stateField.append(stateSelect);
    filters.append(stateField);
  }
  for (const key of supported) {
    const [label, input] = labelInput(
      `${key[0].toUpperCase() + key.slice(1)} filter`,
      current.filter[key] ?? "",
    );
    filters.append(label);
    inputs[key] = input;
  }
  let propPredInput = null;
  let propPredFeedback = null;
  if (current.className === "node" || current.className === "edge") {
    const predLabel = el("label", "Property predicates (JSON)");
    propPredInput = el("textarea", null, {
      class: "predicate-input",
      "aria-label": "Property predicates (JSON)",
      placeholder: '[{"key":"priority","op":"gte","value":5}]',
    });
    propPredInput.value =
      current.propertyPredicatesDraft !== undefined
        ? current.propertyPredicatesDraft
        : Array.isArray(current.filter.property_predicates) &&
            current.filter.property_predicates.length
          ? JSON.stringify(current.filter.property_predicates)
          : "";
    propPredInput.addEventListener("input", () => {
      current.propertyPredicatesDraft = propPredInput.value;
    });
    predLabel.append(propPredInput);
    filters.append(predLabel);
    propPredFeedback = el("div", null, {
      role: "status",
      "aria-label": "Browse predicate feedback",
    });
    if (current.browseFeedback) propPredFeedback.append(el("p", current.browseFeedback));
    filters.append(propPredFeedback);
  }
  const apply = el("button", "Apply filters", { type: "submit" });
  filters.append(apply);
  filters.addEventListener("submit", (event) => {
    event.preventDefault();
    run(() => {
      const filter = {
        ...(current.filter.collection ? { collection: current.filter.collection } : {}),
      };
      if (scopeSelect) {
        const chosenScope = decodeScopeOption(scopeSelect.value);
        activeScope = chosenScope;
        if (chosenScope !== null) filter.scope = chosenScope;
      }
      if (stateSelect && stateSelect.value) {
        filter.state = stateSelect.value;
      }
      for (const [k, input] of Object.entries(inputs)) if (input.value) filter[k] = input.value;
      if (propPredInput) {
        const parsed = parsePredicateDraft(propPredInput.value);
        if (!parsed.ok) {
          current.browseFeedback = parsed.message;
          propPredFeedback.replaceChildren(el("p", parsed.message));
          return;
        }
        current.browseFeedback = null;
        if (parsed.value.length) filter.property_predicates = parsed.value;
      }
      return page(current.className, filter, "0", current.sample);
    });
  });
  if (current.filter.state === "active")
    panel.append(
      el(
        "p",
        "Note: state = active without --no-show-inactive includes superseded active-state revisions.",
        { class: "muted", "data-testid": "browse-active-state-note" },
      ),
    );
  if (current.filter.attribute)
    panel.append(
      el(
        "p",
        "Stored scalar attribute materialization does not prove body-field absence or vector readiness.",
        { class: "muted" },
      ),
    );
  if (current.className === "node" || current.className === "edge")
    panel.append(
      el(
        "p",
        "Property predicates match declared Filterable properties in canonical_property_values only.",
        { class: "muted", "data-testid": "browse-property-predicate-note" },
      ),
    );
  panel.append(
    filters,
    el(
      "p",
      "Identity lookup is exact within the selected object class. Arbitrary ad-hoc SQL predicates are unavailable.",
      { class: "muted" },
    ),
  );
  const list = el("div", null, { class: "record-list", role: "list" });
  if (!current.data.items.length)
    list.append(
      el(
        "p",
        current.data.status === "complete"
          ? "No records in this scope."
          : "No matches in the examined range; incomplete work or classification cannot prove absence.",
      ),
    );
  for (const item of current.data.items) {
    const operational = item.class === "current" || item.class === "log";
    const name = operational
      ? `${item.collection_name} / ${item.record_key ?? "(key withheld or unavailable)"}${item.class === "log" ? ` / entry ${item.entry_id}` : ""}`
      : (item.logical_id ?? `${item.class} cursor ${item.write_cursor}`);
    const b = button(
      `Inspect ${name}`,
      async () => {
        current.selected = item.handle;
        await openDetail(item.handle);
      },
      { "data-handle": item.handle },
    );
    if (current.sample) {
      const fields = el("section", null, { "aria-label": `Observed fields for ${name}` });
      const observation = item.field_observation;
      fields.append(
        el(
          "p",
          `Content sample: ${observation.state}; root kind: ${observation.root_kind ?? "not inferred"}; complete for this record: ${observation.complete_for_this_record}`,
        ),
      );
      for (const field of observation.names) fields.append(el("p", field));
      list.append(fields);
    }
    const preview=item.display_preview;
    recordDisplay(list,preview);
    const scopeTag =
      isMultiScope() || (item.scope !== undefined && item.scope !== "")
        ? ` · scope ${item.scope === "" ? '""' : item.scope}`
        : "";
    const stateTag = item.class === "node" && item.state ? ` · state ${item.state}` : "";
    list.append(
      b,
      el(
        "span",
        `${item.kind ?? item.mode}${stateTag}${scopeTag} · ${item.payload_status} · cursor ${item.write_cursor}`,
        { class: "badge" },
      ),
    );
  }
  panel.append(list);
  if (current.data.scope.continuation)
    panel.append(
      button("Next page", () =>
        page(current.className, current.filter, current.data.scope.continuation, current.sample, current.limit ?? 50),
      ),
    );
  renderExportBar(panel, current, {
    mode: "browse",
    title: "Export filtered subset",
    buttonLabel: "Export subset",
    browseHint:
      current.after && current.after !== "0"
        ? "Starting from cursor 0 (full filtered subset) — streams matching records under live D-01 re-evaluation to a new local file (0o600, O_EXCL, max 32 MiB)."
        : "Streams matching records under live D-01 re-evaluation to a new local file (0o600, O_EXCL, max 32 MiB).",
    buildSource: () => ({
      mode: "browse",
      class: current.className,
      filter: current.filter ?? {},
      after: "0",
    }),
  });
  scope(panel, current.data);
  const owner = current.data;
  bind(owner, () => {
    if (current.data !== owner) return;
    current.data = null;
    current.returnFocus?.replaceChildren();
    current.returnFocus = null;
  });
  if (current.selected)
    queueMicrotask(() => root.querySelector(`[data-handle="${current.selected}"]`)?.focus());
}
async function copyField(handle, field, start = 0, end = null, decodeString = false) {
  const version = cacheVersion;
  let offset = start,
    text = "",
    bytes = 0,
    nullValue = false;
  do {
    const n = end === null ? 262144 : Math.min(262144, end - offset);
    if (n <= 0) break;
    const data = await api({ op: "chunk", handle, field, offset: String(offset), limit: n });
    if (data.state === "null") {
      text = "null";
      nullValue = true;
      break;
    }
    bytes += new TextEncoder().encode(data.text).length;
    if (bytes > 20 * 1024 * 1024) throw Error("copy_budget_exhausted");
    text += data.text;
    if (!data.continuation) break;
    offset = Number(data.continuation);
  } while (end === null || offset < end);
  if (!(await validate({ kind: "detail", handle })) || version !== cacheVersion)
    throw Error("reference_expired");
  if (decodeString) {
    text = JSON.parse(text);
    if (
      typeof text !== "string" ||
      /[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/u.test(text)
    )
      throw Error("unsupported_value_encoding");
  }
  await navigator.clipboard.writeText(text);
  say(nullValue ? "Copied null as JSON null." : "Copied exact stored value.");
}
async function tree(parent, handle, start = 0, accept = () => true, field = "body") {
  const data = await api({ op: "tree", handle, field, start: String(start), after: null }, true, accept);
  drawTree(parent, handle, data, accept, data.field ?? field);
}
function drawTree(parent, handle, data, accept, field = "body") {
  const targetField = data.field ?? field ?? "body";
  const list = el("ul", null, { class: "tree", role: "tree" });
  for (const item of data.items) {
    const li = el("li", null, { role: "treeitem" }),
      name = item.key ?? String(item.index);
    li.append(el("span", `${name}: `));
    if (item.expandable) {
      let expanded = false;
      const contents = el("div"),
        toggle = button(
          `Expand ${name}`,
          async () => {
            if (expanded) {
              contents.replaceChildren();
              toggle.textContent = `Expand ${name}`;
              toggle.setAttribute("aria-expanded", "false");
              expanded = false;
            } else {
              await tree(contents, handle, Number(item.start), () => accept() && !data.evicted, targetField);
              toggle.textContent = `Collapse ${name}`;
              toggle.setAttribute("aria-expanded", "true");
              expanded = true;
            }
          },
          { "aria-expanded": "false" },
        );
      li.append(toggle, el("span", item.kind, { class: "badge" }), contents);
    } else
      li.append(
        el("span", item.lexeme, { class: "value" }),
        item.preview_truncated
          ? el("span", " (preview; copy exact range)", { class: "muted" })
          : el("span", ""),
      );
    li.append(
      button(`Copy value ${name}`, () =>
        copyField(handle, targetField, Number(item.start), Number(item.end), item.kind === "string"),
      ),
      button(`Copy raw JSON ${name}`, () =>
        copyField(handle, targetField, Number(item.start), Number(item.end)),
      ),
    );
    list.append(li);
  }
  parent.append(list);
  if (data.continuation)
    parent.append(
      button("More structured fields", async () => {
        const next = await api({ op: "tree", handle, field: targetField, start: data.start, after: data.continuation }, true, () => accept() && !data.evicted);
        drawTree(parent, handle, next, accept, targetField);
      }),
    );
  bind(data, () => {
    list.replaceChildren(
      el("li", "Structured observation evicted. Collapse and expand explicitly to read again."),
    );
  });
}
function renderDetail() {
  const current = view,
    { panel: host } = shell();
  if (current.workspace) {
    current.workspace.firstElementChild.replaceWith(host.firstElementChild);
    host.replaceWith(current.workspace);
    return;
  }
  const panel = host;
  panel.classList.add("record-workspace");
  panel.append(button("Refresh this view", refreshView));
  current.workspace = panel;
  const owner = current.data;
  const ownsWorkspace = () => current.data === owner && !owner.evicted && current.workspace === panel;
  const field = current.field ?? current.data.selected_field ?? "body";
  panel.append(el("h2", field === "body" ? "Record detail" : `Full field: ${field}`));
  const preview=current.data.record.display_preview;
  recordDisplay(panel,preview);
  if (current.data.record.scope !== undefined) {
    const scopeVal = current.data.record.scope;
    panel.append(
      el(
        "p",
        `Scope: ${scopeVal === "" ? '"" (empty / default namespace)' : scopeVal === null ? "SQL NULL" : String(scopeVal)}`,
        { class: "record-scope muted" },
      ),
    );
  }
  const buttons = el("div", null, { class: "actions" });
  if (current.data.record.class === "attribute")
    buttons.append(
      button("Copy exact identity", () => copyField(current.handle, "attribute_name")),
    );
  else if (current.data.record.logical_id !== null && current.data.record.logical_id !== undefined)
    buttons.append(button("Copy exact identity", () => copyField(current.handle, "logical_id")));
  else if (current.data.record.record_key !== undefined)
    buttons.append(button("Copy exact record key", () => copyField(current.handle, "record_key")));
  if (current.data.record.class === "log")
    buttons.append(button("Copy exact entry ID", () => copyField(current.handle, "entry_id")));
  buttons.append(button("Copy content", () => copyField(current.handle, field)));
  if (["node", "edge", "current", "log"].includes(current.data.record.class)) {
    buttons.append(
      button("Bookmark record", () => addBookmarkFromDetail(current), {
        "data-testid": "bookmark-record-btn",
      }),
    );
  }
  if (["node", "edge", "attribute"].includes(current.data.record.class))
    buttons.append(button("Indexed text", () => openLexical(current.handle)),button("Stored vectors",()=>openVectors(current.handle)));
  if (["node","edge"].includes(current.data.record.class)) buttons.append(button("Stored graph",()=>openGraph(current.handle)),button("Provenance and history",()=>openInvestigation(current.handle)));
  if (field === "body" && current.data.record.retained_erasure_pending && pair.policy.show_erased) {
    const [label, destination] = labelInput("Local export destination");
    panel.append(label);
    buttons.append(
      button("Export retained content", async () => {
        const result = await api({
          op: "export",
          handle: current.handle,
          destination: destination.value,
        });
        say(
          result.status === "complete"
            ? "Retained-content export complete."
            : `Export ${result.status}; the local file may be incomplete.`,
        );
      }),
    );
  }
  const facts = el("section", null, { class: "record-facts", "aria-label": "Observed record facts" });
  facts.append(el("h3", "Observed record facts"));
  const originalFacts=el("div");
  const f=current.data.facts;
  facts.append(el("p",`Storage: ${f.storage.state} · ${f.storage.representation.replaceAll("_"," ")}; inspection: ${f.eligibility.inspection}.`),el("p",`Representation read: ${f.readiness.representation_read}; retrieval readiness and eligibility: ${f.readiness.retrieval} / ${f.eligibility.retrieval}.`),el("p",`Session dense runtime: ${f.runtime.dense_query}; these inspection facts do not establish selection by an earlier query.`),el("p",`Read source: ${f.storage.source}; read time: ${epochUTC(current.data.context.read_started_epoch_ms,"milliseconds")??"unknown"}.`));
  for (const [name, fact] of Object.entries(f)) { originalFacts.append(el("h4",name));metadata(originalFacts,fact); }
  exactEvidence(facts,"Exact observed record facts",originalFacts);
  const identityHeading=el("h3","Identity and system metadata");
  panel.append(buttons, identityHeading);
  metadata(panel, current.data.record, current);
  panel.append(facts);
  if (current.data.record.class === "node" || current.data.record.class === "edge")
    panel.append(
      el(
        "p",
        current.data.record.revision_id === null
          ? "No recorded revision evidence"
          : "Revision evidence: recorded",
      ),
    );
  const contentHeading=el("h3",field === "body" ? "Stored content" : `Full stored field: ${field}`);
  panel.append(contentHeading);
  const content = current.data.content;
  const display = el(
    "pre",
    content.state === "null" ? "null" : content.state === "empty" ? "Empty string" : content.text,
    { class: "content" },
  );
  const chunkContext = el("pre", JSON.stringify(current.data.context, null, 2), { class: "chunk-context" });
  panel.append(display, chunkContext);
  let displayedObservation = current.data;
  function showChunk(part) {
    if (!current.data) return;
    displayedObservation = part;
    display.textContent = part.state === "null" ? "null" : part.state === "empty" ? "Empty string" : part.text;
    chunkContext.textContent = JSON.stringify(part.context, null, 2);
    bind(part, () => {
      if (displayedObservation !== part) return;
      display.textContent = "Chunk observation evicted. Refresh explicitly to read again.";
      chunkContext.textContent = "";
      back.disabled = true;
      forward.disabled = true;
    });
  }
  const paging = el("div", null, { class: "actions" });
  let next = content.continuation,
    offset = 0;
  const previous = [];
  const back = button("Previous content chunk", async () => {
    if (!previous.length) return;
    next = String(offset);
    offset = previous.pop();
    const part = await api({
      op: "chunk",
      handle: current.handle,
      field,
      offset: String(offset),
      limit: 65536,
    }, true, ownsWorkspace);
    showChunk(part);
    back.disabled = previous.length === 0;
    forward.disabled = next === null;
  });
  const forward = button("Next content chunk", async () => {
    if (next === null) return;
    previous.push(offset);
    offset = Number(next);
    const part = await api({
      op: "chunk",
      handle: current.handle,
      field,
      offset: String(offset),
      limit: 65536,
    }, true, ownsWorkspace);
    showChunk(part);
    next = part.continuation;
    back.disabled = previous.length === 0;
    forward.disabled = next === null;
  });
  back.disabled = true;
  forward.disabled = next === null;
  paging.append(back, forward);
  panel.append(paging);
  const structured = el("section", null, { "aria-label": "Structured content" });
  panel.append(structured);
  if (
    (field === "body" || field === "properties") &&
    current.data.record.class !== "attribute" &&
    /^[\s]*[\[{]/.test(content.text)
  )
    run(async () => {
      structured.append(el("h3", "Structured values"));
      await tree(structured, current.handle, 0, ownsWorkspace, field);
    });
  let propertiesSection = null;
  if (field === "body" && ["node", "edge"].includes(current.data.record.class)) {
    const rec = current.data.record;
    propertiesSection = el("section", null, {
      class: "record-properties",
      "aria-label": "Properties",
    });
    propertiesSection.append(el("h3", "Properties"));
    if (rec.properties_status === "refused") {
      propertiesSection.append(
        el("p", "refused (erasure-pending)", { class: "properties-status muted" }),
      );
    } else if (rec.properties_status === "available") {
      if (rec.properties_bytes === null || rec.properties_bytes === undefined || rec.properties === null) {
        propertiesSection.append(el("p", "null", { class: "properties-null" }));
      } else {
        propertiesSection.append(
          el(
            "p",
            `Stored bytes: ${rec.properties_bytes} · storage type: ${rec.properties_storage ?? "unknown"}`,
            { class: "properties-meta muted" },
          ),
        );
        const propActions = el("div", null, { class: "actions" });
        propActions.append(
          button("Open full properties", () => openField(current, "properties")),
          button("Copy full properties", () => copyField(current.handle, "properties")),
        );
        propertiesSection.append(propActions);
        const propText = String(rec.properties);
        propertiesSection.append(
          el("pre", propText === "" ? "Empty string" : propText, { class: "properties-preview" }),
        );
        const shown = new TextEncoder().encode(propText).length;
        const total = Number(rec.properties_bytes);
        if (shown < total) {
          propertiesSection.append(
            el(
              "p",
              `Preview: ${shown} of ${total} stored bytes; open or copy the full properties.`,
              { class: "muted" },
            ),
          );
        }
        if (total <= 16384 && /^[\s]*[\[{]/.test(propText)) {
          const propTree = el("div", null, {
            class: "properties-tree",
            "aria-label": "Structured properties",
          });
          propertiesSection.append(propTree);
          run(async () => {
            await tree(propTree, current.handle, 0, ownsWorkspace, "properties");
          });
        }
      }
    }
    panel.append(propertiesSection);
  }
  const associations = el("section", null, { "aria-label": "Recorded associations" });
  panel.append(associations);
  if (current.data.record.class === "attribute") {
    associations.append(el("h3", "Verified canonical origin"));
    metadata(associations, current.data.record.origin);
    associations.append(button("Open verified canonical origin", async () => {
      await openDetail(current.data.origin_reference.handle);
    }));
  } else if (field === "body") {
    if (["node", "edge"].includes(current.data.record.class))
      run(() => renderAssociations(associations, current));
    else
      associations.append(
        el(
          "p",
          "Canonical source and attribute links are not applicable to this operational record.",
        ),
      );
  }
  for(const node of [facts,contentHeading,display,paging,structured,...(propertiesSection?[propertiesSection]:[]),associations])panel.insertBefore(node,identityHeading);
  scope(panel, current.data);
  bind(owner, () => {
    if (current.data !== owner) return;
    current.data = null;
    scrubDOM(current.workspace);
    current.workspace = null;
    current.associations = null;
    current.returnFocus = null;
    if (view === current) queueMicrotask(()=>{if(view===current)render();});
  });
}
await run(async () => {
  const response = await fetch("/handshake");
  if (!response.ok) throw Error("local_access_denied");
  const info = await response.json();
  if (info.build !== BUILD || info.protocol !== 1) throw Error("expired");
  initialPath = info.path ?? "";
  pair = {
    build: info.build,
    protocol: info.protocol,
    launch: info.launch,
    attachment: info.attachment,
  };
  pair.policy = info.policy;
  const policy = pair.policy;
  delete pair.policy;
  Object.defineProperty(pair, "policy", { value: policy, enumerable: false });
  selector();
  attachmentStatus();
});

async function renderAssociations(parent, current) {
  const owner = current.data;
  const data = await api({ op: "associations", handle: current.handle }, true, () => current.data === owner && !owner.evicted);
  if (current.data !== owner || owner.evicted) return;
  current.associations = data;
  current.associationsExtraTargets = [];
  parent.append(el("h3", "Recorded object links"));
  const appendTargetRow = (container, label, target) => {
    const name =
      target.logical_id ?? target.revision_id ?? `${target.class} cursor ${target.write_cursor}`;
    const descriptionId = `associated-target-${target.handle}`;
    const description = el(
      "span",
      `${target.class} · ${target.revision_id ? `recorded revision ${target.revision_id}` : "no recorded revision evidence"} · internal write cursor ${target.write_cursor}`,
      { id: descriptionId, class: "badge" },
    );
    container.append(
      button(
        `Open ${label} ${name}`,
        async () => {
          await openDetail(target.handle);
        },
        { "aria-describedby": descriptionId },
      ),
      description,
    );
  };
  for (const link of data.links) {
    const label = link.kind.replaceAll("_", " ");
    const groupBox = el("div", null, { class: `association-group association-${link.kind}` });
    let loadedCount = link.targets.length;
    const summaryLine = el(
      "p",
      `${label}: ${link.resolution}; visible targets ${loadedCount}${link.truncated ? " (partial)" : ""}`,
      { class: "muted", "data-testid": `associations-summary-${link.kind}` },
    );
    const targetList = el("div", null, { class: "association-targets" });
    groupBox.append(summaryLine, targetList);
    for (const target of link.targets) appendTargetRow(targetList, label, target);
    if (link.kind === "recorded_derived") {
      let continuation = link.continuation ?? null;
      let continuationReason = link.continuation_reason ?? null;
      let inFlight = false;
      const pagerBox = el("div", null, { class: "actions" });
      const reasonBox = el("div", null, { class: "muted", "data-testid": "associations-continuation-reason" });
      const pagerFeedback = el("div", null, { role: "status", "aria-label": "Associations pagination feedback" });
      const updatePager = () => {
        pagerBox.replaceChildren();
        reasonBox.replaceChildren();
        if (continuationReason) {
          reasonBox.append(el("p", `Pagination stopped (${continuationReason}).`, { class: "muted" }));
        }
        if (!continuation) return;
        const loadBtn = button(
          inFlight ? "Loading derived children…" : "Load more derived children",
          async () => {
            if (inFlight || !continuation) return;
            inFlight = true;
            pagerFeedback.replaceChildren();
            updatePager();
            try {
              const nextData = await api(
                {
                  op: "associations",
                  handle: current.handle,
                  derived_after: continuation,
                  derived_limit: 200,
                },
                false,
                () => current.data === owner && !owner.evicted,
                { localFailureCodes: ["invalid_range", "reference_expired"] },
              );
              if (current.data !== owner || owner.evicted) return;
              const nextLink = (nextData.links ?? []).find((l) => l.kind === "recorded_derived");
              if (!nextLink) {
                continuation = null;
                continuationReason = null;
                return;
              }
              for (const target of nextLink.targets ?? []) {
                current.associationsExtraTargets.push(target);
                appendTargetRow(targetList, label, target);
                loadedCount += 1;
              }
              continuation = nextLink.continuation ?? null;
              continuationReason = nextLink.continuation_reason ?? null;
              summaryLine.textContent = `${label}: ${nextLink.resolution}; visible targets ${loadedCount}${nextLink.truncated ? " (partial)" : ""}`;
            } catch (error) {
              if (!error.silent && current.data === owner && !owner.evicted) {
                pagerFeedback.replaceChildren(
                  el(
                    "p",
                    `Could not load more derived children (${error.message}${formatValidationSuffix(error)}).`,
                    { class: "action-error" },
                  ),
                );
              }
            } finally {
              inFlight = false;
              if (current.data === owner && !owner.evicted) updatePager();
            }
          },
          { "data-testid": "associations-load-more-derived" },
        );
        loadBtn.disabled = inFlight;
        pagerBox.append(loadBtn);
      };
      updatePager();
      groupBox.append(reasonBox, pagerBox, pagerFeedback);
    }
    parent.append(groupBox);
  }
  parent.append(el("h3", "Materialized attributes"));
  if (!data.attributes.length)
    parent.append(
      el(
        "p",
        data.attributes_complete
          ? "No verified attribute materializations for this revision."
          : "Materializations are not fully covered by this response budget.",
      ),
    );
  for (const attribute of data.attributes) {
    if (attribute.handle)
      parent.append(
        button(`Open materialized attribute ${attribute.name}`, async () => {
          await openDetail(attribute.handle);
        }),
      );
    parent.append(
      el("p", attribute.name),
      el("pre", attribute.value === null ? "null" : attribute.value, { class: "attribute-value" }),
      el(
        "p",
        `Stored bytes: ${attribute.total_bytes ?? "null"}; preview limit: ${attribute.preview_limit}`,
        { class: "muted" },
      ),
    );
  }
  parent.append(el("h3", "Materialized property values"));
  const propValues = data.property_values ?? [];
  if (!propValues.length)
    parent.append(
      el(
        "p",
        data.property_values_complete !== false
          ? "No verified property-value materializations for this revision."
          : "Property-value materializations are not fully covered by this response budget.",
      ),
    );
  for (const pv of propValues) {
    const entry = el("div", null, { class: "property-value-entry" });
    entry.append(
      el("p", `${pv.name} (${pv.value_type} · ${pv.entity_class})`),
      el(
        "pre",
        pv.value === null || pv.value === undefined
          ? "null"
          : pv.value === ""
            ? "Empty string"
            : String(pv.value),
        { class: "property-value" },
      ),
      el(
        "p",
        `Stored bytes: ${pv.total_bytes ?? "null"}; preview limit: ${pv.preview_limit}`,
        { class: "muted" },
      ),
    );
    parent.append(entry);
  }
  parent.append(el("h3", "Declarations and observed materialization"));
  for (const projection of data.projections) metadata(parent, projection);
  parent.append(el("p", "Association facts use a separate read observation.", { class: "muted" }));
  scope(parent, data);
  bind(data, () =>
    parent.replaceChildren(el("p", "Association observation evicted; reopen explicitly.")),
  );
}

setInterval(() => {
  if (!pair?.attachment || polling || root.getAttribute("aria-busy") === "true") return;
  polling = true;
  const current = view, token = navigation;
  run(() => validate(current, () => current === view && token === navigation)).finally(() => {
    polling = false;
  });
}, 500);


async function openLexical(handle = null) {
  const current = view, focus = document.activeElement, token = ++navigation;
  const source = await api(handle
    ? {op:"indexed",handle,offset:"0",limit:4096}
    : {op:"catalog"}, true, () => token === navigation);
  const declarations=handle?await api({op:"catalog"},true,()=>token===navigation):source;
  updateDiscoveredScopes(declarations);
  remember(current,focus);
  view = {kind:"lexical",handle,data:source,source,declarations,request:{route:"body",query:"",property:null,filter:{},view:{},...(activeScope!==null?{scope:activeScope}:{}),limit:10}};
  render();
}
function highlightNative(parent, snippet) {
  const bytes = new TextEncoder().encode(snippet.text), decoder = new TextDecoder("utf-8",{fatal:true});
  let offset = 0;
  for (const [start,end] of snippet.highlights) {
    if (!Number.isInteger(start) || !Number.isInteger(end) || start < offset || end <= start || end > bytes.length)
      throw Error("unsupported_value_encoding");
    parent.append(document.createTextNode(decoder.decode(bytes.slice(offset,start))),el("mark",decoder.decode(bytes.slice(start,end))));
    offset = end;
  }
  parent.append(document.createTextNode(decoder.decode(bytes.slice(offset))));
}
async function copyLexical(current,text) {
  const version = cacheVersion, token = navigation;
  const accept = () => view === current && token === navigation;
  if (!(await validate(current,accept)) || version !== cacheVersion || !accept()) return;
  await navigator.clipboard.writeText(text);
  say("Observed text copied exactly; displayed completeness and observation scope apply.");
}
function renderLexical() {
  const current = view, {panel:host} = shell();
  if (current.workspace) {
    current.workspace.firstElementChild.replaceWith(host.firstElementChild);
    host.replaceWith(current.workspace);
    return;
  }
  const panel=host, owner=current.data;
  current.workspace=panel;
  panel.classList.add("lexical-workspace");
  panel.append(el("h2","Text retrieval"),button("Refresh this view",refreshView));
  const indexed=el("section",null,{"aria-label":"Stored indexed text"});
  indexed.append(el("h3","Stored indexed text"));
  if(current.source?.evicted)indexed.append(el("p","Original source observation is no longer retained; the result below keeps its own original context."));
  if (current.handle && !current.source?.evicted) {
    const parts=current.source?.items ?? [];
    if (!parts.length) indexed.append(el("p","No stored lexical materialization observed in this read; retrieval readiness and eligibility remain unevaluated."));
    for (const part of parts) {
      const section=el("section",null,{class:"indexed-part"});
      section.append(el("h4",part.key),el("pre",part.text,{class:"indexed-content"}),el("p",`${part.offset} of ${part.total_bytes ?? "null"} bytes; complete ${part.complete}. ${part.evidence}`));
      section.append(el("pre",JSON.stringify({index:part.index,field:part.field,configured_tokenizer:part.configured_tokenizer,effective_tokenizer:part.effective_tokenizer,effective_ddl:part.effective_ddl},null,2)));
      const controls=el("div",null,{class:"actions"});
      controls.append(button(`Copy indexed window ${part.key}`,()=>copyLexical(current,part.text)));
      if (part.continuation) controls.append(button(`Next indexed window ${part.key}`,async()=>{
        const token=++navigation;
        const observation=await api({op:"indexed",handle:current.handle,key:part.key,offset:part.continuation,limit:65536},true,()=>token===navigation&&view===current);
        current.source=observation;current.workspace=null;render();
      }));
      section.append(controls);indexed.append(section);
    }
    indexed.append(el("pre",JSON.stringify(current.source.context,null,2),{class:"indexed-context"}));
  } else indexed.append(el("p","Select Indexed text from an exact record to inspect its stored representations."));
  panel.append(indexed);
  const form=el("form",null,{"aria-label":"Native lexical query"});
  const routeLabel=el("label","Lexical route"),route=el("select",null,{"aria-label":"Lexical route"});
  for (const [value,name] of [["body","Body and edge text"],["property","Named property text"],["bm25f","BM25F substrate"]]) {
    const option=el("option",name,{value});route.append(option);
  }
  route.value=current.request.route;routeLabel.append(route);form.append(routeLabel);
  let scopeSelect=null;
  if(isMultiScope()||current.request.scope!==undefined){
    const scopeField=el("label","Scope filter");
    scopeSelect=buildScopeSelect("Scope filter",current.request.scope??null,true);
    scopeField.append(scopeSelect);form.append(scopeField);
  }
  const make=(label,value="")=>{const [node,input]=labelInput(label,value ?? "");form.append(node);return input;};
  const choices=propertyChoices(current.declarations??(current.source?.projections?current.source:null));
  const property=make("Property name",current.request.property ?? choices[0] ?? "");
  const options=el("datalist",null,{id:"declared-properties"});for(const name of choices)options.append(el("option",null,{value:name}));property.setAttribute("list","declared-properties");form.append(options);
  const queryFeedback=el("div",null,{role:"status","aria-label":"Lexical query feedback"});if(current.queryFeedback)queryFeedback.append(el("p",current.queryFeedback));
  form.append(el("p",choices.length?`Declared searchable properties: ${choices.join(", ")}${current.declarations?.scope?.projections_complete===false?" (partial declaration listing)":""}`:"No exact property FTS declaration available; refresh declarations explicitly.",{class:"muted"}),queryFeedback);
  property.disabled=route.value!=="property";
  const query=make("Query text",current.request.query);
  const limit=make("Result limit",String(current.request.limit));limit.type="number";limit.min="1";limit.max="100";
  const filterInputs={};
  for (const [key,label] of [["kind","Kind filter"],["source_type","Source type filter"],["status","Status filter"],["created_after","Created after epoch seconds"]])
    filterInputs[key]=make(label,current.request.filter[key]);
  const attribute=make("Filter attribute name",current.request.filter.attributes?.[0]?.[0]);
  const attributeValue=make("Filter attribute value",current.request.filter.attributes?.[0]?.[1]);
  const predLabel=el("label","Property predicates (JSON)");
  const predInput=el("textarea",null,{class:"predicate-input","aria-label":"Property predicates (JSON)",placeholder:'[{"key":"tier","op":"eq","value":"gold"}]'});
  predInput.value=current.propertyPredicatesDraft??(current.request.filter.property_predicates?.length?JSON.stringify(current.request.filter.property_predicates):"");
  predLabel.append(predInput);
  form.append(predLabel,el("p","Optional F3 property predicate array (JSON). Note: browser JSON.parse precision is ±(2^53 - 1); direct /api preserves full i64.",{class:"muted"}));
  const viewInputs={};
  for (const [key,label] of [["include_superseded","Include superseded in query"],["include_inactive","Include inactive in query"],["include_out_of_window","Include outside validity window in query"]]) {
    const node=el("label",label),input=el("input",null,{type:"checkbox"});input.checked=!!current.request.view[key];node.append(input);form.append(node);viewInputs[key]=input;
  }
  const validAt=make("Valid at epoch seconds",current.request.view.valid_as_of);
  const collapseBox=el("div",null,{class:"collapse-controls"});
  const [collapseByLabel,collapseByInput]=labelInput("Collapse by property",current.request.collapse?.collapse_by ?? "");
  const [collapseMaxLabel,collapseMaxInput]=labelInput("Max per group (1–100)",current.lexicalMaxPerGroupDraft ?? String(current.request.collapse?.max_per_group ?? 1));
  collapseMaxInput.type="number";collapseMaxInput.min="1";collapseMaxInput.max="100";
  collapseBox.append(collapseByLabel,collapseMaxLabel);
  form.append(collapseBox);
  const bm25f=route.value==="bm25f";
  for (const input of [...Object.values(filterInputs),attribute,attributeValue,predInput,...Object.values(viewInputs),validAt,collapseByInput,collapseMaxInput]) input.disabled=bm25f;
  form.append(el("p",bm25f
    ? "Native BM25F: active/current nodes and native dependency eligibility; own-node validity windows ignored. No native filters/view/limit/collapse. Limit truncates native output. Query tokens are OR terms."
    : "Native plain-text query compiler. Query view is independent of stored inspection policy. Body scores use RRF; property scores use negated SQLite BM25. No missing-result cause is inferred."));
  function save() {
    current.propertyPredicatesDraft=predInput.value;
    current.lexicalMaxPerGroupDraft=collapseMaxInput.value;
    const filter={},readView={};
    let collapse=null;
    if (route.value!=="bm25f") {
      for (const [key,input] of Object.entries(filterInputs)) if(input.value!=="")filter[key]=input.value;
      if(attribute.value!=="" || attributeValue.value!=="")filter.attributes=[[attribute.value,attributeValue.value]];
      const parsedPreds=parsePredicateDraft(predInput.value);
      if(parsedPreds.ok&&parsedPreds.value.length)filter.property_predicates=parsedPreds.value;
      for (const [key,input] of Object.entries(viewInputs)) readView[key]=input.checked;
      if(validAt.value!=="")readView.valid_as_of=validAt.value;
      if(collapseByInput.value.trim()){
        const parsedMax=parseBoundedInt(collapseMaxInput.value,1,100,1,"Max per group");
        collapse={collapse_by:collapseByInput.value.trim(),max_per_group:parsedMax.ok?parsedMax.value:1};
      }
    }
    const selectedScope=scopeSelect?decodeScopeOption(scopeSelect.value):(current.request.scope??null);
    current.request={route:route.value,query:query.value,property:route.value==="property"?property.value:null,filter,view:readView,...(selectedScope!==null?{scope:selectedScope}:{}),...(collapse?{collapse}:{}),limit:Number(limit.value)};
  }
  form.addEventListener("input",save);
  if(scopeSelect)scopeSelect.addEventListener("change",save);
  route.addEventListener("change",()=>{save();current.workspace=null;render();});
  async function execute() {
    save();
    if(current.request.route==="property"&&!choices.includes(property.value)){
      current.queryFeedback=`Choose a declared searchable property: ${choices.join(", ")||"none available; refresh declarations"}.`;
      queryFeedback.replaceChildren(el("p",current.queryFeedback));return;
    }
    if(current.request.route!=="bm25f"){
      const parsedPreds=parsePredicateDraft(predInput.value);
      if(!parsedPreds.ok){
        current.queryFeedback=parsedPreds.message;
        queryFeedback.replaceChildren(el("p",current.queryFeedback));return;
      }
      if(parsedPreds.value.length)current.request.filter.property_predicates=parsedPreds.value;
      else delete current.request.filter.property_predicates;
      if(collapseByInput.value.trim()){
        const parsedMax=parseBoundedInt(collapseMaxInput.value,1,100,1,"Max per group");
        if(!parsedMax.ok){
          current.queryFeedback=parsedMax.message;
          queryFeedback.replaceChildren(el("p",current.queryFeedback));return;
        }
        current.request.collapse={collapse_by:collapseByInput.value.trim(),max_per_group:parsedMax.value};
      }
    }
    if(!query.value.trim()){
      current.queryFeedback="Operation did not complete (invalid_range); enter query text. Previous results retain their original request.";
      queryFeedback.replaceChildren(el("p",current.queryFeedback));return;
    }
    const token=++navigation;
    let data;try{data=await api({op:"lexical",...current.request},true,()=>token===navigation&&view===current);}
    catch(error){if(error.silent||token!==navigation||view!==current)return;current.queryFeedback=`Operation did not complete (${error.message}${formatValidationSuffix(error)}); check the selected property and request. Previous results retain their original request.`;if(queryFeedback.isConnected)queryFeedback.replaceChildren(el("p",current.queryFeedback));else render();return;}
    current.queryFeedback=null;
    scrubDOM(current.workspace);current.returnFocus=null;
    current.data=data;current.workspace=null;render();
    say(data.items.length ? `Returned ${data.items.length} permitted native matches; original ranks preserved.` : "No permitted matches in this bounded native result. Absence cause is not established.");
  }
  form.append(button("Run lexical query",execute,{type:"button"}));
  form.addEventListener("submit",event=>{event.preventDefault();run(execute);});
  panel.insertBefore(form,indexed);
  if (current.data.query_context) {
    const results=el("section",null,{class:"lexical-results","aria-label":"Lexical results"});
    observationSummary(results,current.data);
    pinControls(results,current,current.data);
    results.append(el("h3",`Native results: ${current.data.scope.score_family} (${current.data.scope.score_direction})`));
    const lexGrouping=current.data.query_context?.grouping;
    if(lexGrouping&&typeof lexGrouping==="object"){
      const gBox=el("section",null,{class:"grouping-summary","aria-label":"Grouping diagnostics","data-testid":"lexical-grouping"});
      gBox.append(el("h4","Grouping diagnostics"),el("p",formatGroupingSummary(lexGrouping)));
      results.append(gBox);
    }
    if (!current.data.items.length)results.append(el("p","No permitted matches in this bounded native observation."));
    for (const hit of current.data.items) {
      const card=el("article",null,{class:"lexical-hit"});
      const name=hit.native_id?.value ?? hit.origin.targets[0]?.record.logical_id ?? `cursor ${hit.write_cursor}`;
      card.append(el("h4",`Rank ${hit.rank}: ${name}`),el("p",`${current.data.scope.score_family}: ${hit.score}; ${hit.class}; ${hit.representative_branch}`));
      const originActions=el("div",null,{class:"actions"});card.append(originActions);
      card.append(el("pre",hit.payload.text,{class:"observed-payload"}),el("p",`Original/later payload scope: ${hit.payload.scope}; ${hit.payload.total_bytes ?? "null"} bytes; complete ${hit.payload.complete}`));
      originActions.append(button(`Copy observed text ${hit.rank}`,()=>copyLexical(current,hit.payload.text)));
      if (hit.snippet.state==="available") {
        const snippet=el("pre",null,{class:"native-snippet"});highlightNative(snippet,hit.snippet);card.append(snippet);
        card.append(el("p",`Engine snippet anchor ${hit.snippet.anchor}; cut ${hit.snippet.cut}; ${hit.snippet.scope}; half-open UTF8 byte ranges`));
        card.append(el("pre",JSON.stringify({windows:hit.snippet.windows,spans:hit.snippet.spans,highlights:hit.snippet.highlights},null,2)));
        card.append(button(`Copy observed snippet ${hit.rank}`,()=>copyLexical(current,hit.snippet.text)));
      } else card.append(el("p","no_native_snippet: match spans unavailable for this native route."));
      card.append(el("p",`Origin: ${hit.origin.state}; ${hit.origin.scope}. Record identity: ${hit.origin.all_equal_body_contributors}.`));
      for (const origin of hit.origin.targets)
        originActions.append(button(`Open exact origin ${origin.record.logical_id ?? origin.record.write_cursor}`,()=>openDetail(origin.handle)));
      results.append(card);
    }
    results.append(el("h3","Native query observation"),el("pre",JSON.stringify({request:current.data.request,...current.data.query_context},null,2),{class:"query-context"}),el("h3","Later policy, origin and index observation"),el("pre",JSON.stringify({context:current.data.context,metadata:current.data.metadata,admission:current.data.admission},null,2)));
    renderExportBar(results, current, {
      mode: "handles",
      title: "Export lexical query results",
      buttonLabel: "Export results",
      getHandles: () => dedupeExportHandles(current.data?.items ?? [], 500),
    });
    panel.insertBefore(results,indexed);
    scope(panel,current.data);
  }
  if(current.declarations&&current.declarations!==owner)bind(current.declarations,()=>{current.declarations=null;scrubDOM(current.workspace);current.workspace=null;if(view===current)queueMicrotask(()=>{if(view===current)render();});});
  bind(owner,()=>{
    if(current.data!==owner)return;
    scrubDOM(current.workspace);current.workspace=null;
    if(view===current)queueMicrotask(()=>{if(view===current)render();});
  });
}

async function openVectors(handle=null){
  const current=view,focus=document.activeElement,token=++navigation;
  const source=await api(handle?{op:"vectors",handle}:{op:"catalog"},true,()=>token===navigation);
  if(!handle)updateDiscoveredScopes(source);
  remember(current,focus);
  view={
    kind:"vector",handle,source,data:source,nativeQuery:"",servingScope:activeScope,
    servingPredicatesDraft:"",servingUseGraphArm:false,
    servingCollapseByDraft:"",servingMaxPerGroupDraft:"1",
    servingFilter:{},servingView:{},
    servingGraphSeed:"graph_fts",servingGraphSeedK:"10",servingGraphEdgeKinds:"",servingGraphEdgePredicatesDraft:"",
    servingIncludeSnippets:false,servingIncludeHints:false,
    servingFeedback:null
  };
  render();
}
function vectorOrigins(parent,item){
  const targets=item.origin?.targets??[];
  if(!targets.length)parent.append(el("p","No exact origin exposed by this observation."));
  if(targets.length>1)parent.append(el("p",`${targets.length} recorded origin choices`));
  for(const origin of targets){const name=origin.record.logical_id??origin.record.revision_id??origin.record.write_cursor;
    parent.append(button(`Open exact origin ${name}`,()=>openDetail(origin.handle)));
  }
}
function renderVector(){
  const current=view,{panel:host}=shell();
  if(current.workspace){current.workspace.firstElementChild.replaceWith(host.firstElementChild);host.replaceWith(current.workspace);return;}
  const panel=host;current.workspace=panel;panel.classList.add("vector-workspace");panel.append(el("h2","Vector inspection"));
  const stored=el("section",null,{"aria-label":"Stored vector representations"});stored.append(el("h3","Stored vector representations"));
  if(current.source?.evicted)stored.append(el("p","Original source observation is no longer retained; the result below keeps its own original context."));
  const representations=current.handle&&!current.source?.evicted?current.source.items:[];
  if(!representations?.length)stored.append(el("p","No stored vector materialization observed in this read."));
  if(current.source?.scope?.materialization_note==="absent_under_active_only_retention_policy"){
    stored.append(
      el(
        "p",
        "ActiveOnly retention note (absent_under_active_only_retention_policy): this superseded row has no stored vector under vector_retention = active_only. Schema 42 does not separately persist whether a superseded row was previously embedded and retired vs. superseded prior to embedding.",
        {class:"materialization-note","data-testid":"vector-materialization-note",role:"note"},
      ),
    );
  }
  async function execute(request){
    const token=++navigation,accept=()=>view===current&&navigation===token;
    const data=await api(request,true,accept);if(!accept())return;scrubDOM(current.workspace);current.returnFocus=null;current.data=data;current.lastRequest=request;current.workspace=null;render();
  }
  for(const item of representations??[]){
    const card=el("article",null,{class:"stored-vector"});card.append(el("h4",`Vector row ${item.vector_rowid} · window ${item.window.number??"unknown"}`));
    card.append(el("p",`${item.representation} · profile ${item.profile??"unknown"} · source cursor ${item.source_cursor} · ${item.materialization}`));
    metadata(card,item.producer);metadata(card,item.window);
    const values=el("details");values.append(el("summary",`${item.values?.length??0} stored f32 values`),el("pre",JSON.stringify(item.values,null,2),{class:"vector-values"}));card.append(values);
    card.append(button("Copy observed vector values",()=>copyLexical(current,JSON.stringify(item.values))));
    if(item.window.text!==null&&item.window.text!==undefined)card.append(el("h4","Recorded source window"),el("pre",item.window.text,{class:"vector-window"}));
    if(item.window.coverage==="unknown")card.append(el("p","Window byte end and coverage are unknown."));
    const find=button(`Find similar vector row ${item.vector_rowid}`,()=>execute({op:"neighborhood",handle:current.handle,vector_rowid:item.vector_rowid,after:"0",limit:10}));find.disabled=item.materialization!=="present";
    const compareStages=button(`Compare binary vs exact vector row ${item.vector_rowid}`,()=>execute({op:"vector_stage_compare",handle:current.handle,vector_rowid:item.vector_rowid,limit:10,shortlist_k:50,include_projection:true}));compareStages.disabled=item.materialization!=="present";
    card.append(find,compareStages);vectorOrigins(card,item);stored.append(card);
  }
  panel.append(stored);
  const runtime=current.source.scope?.runtime??{dense_query:current.source.database?.model_runtime==="available_cached_cpu"?"available":"unavailable",reason:current.source.database?.runtime_reason??"no_qualified_cached_runtime"};
  const serving=el("form",null,{"aria-label":"Native cached CPU serving"});serving.append(el("h3","Native cached CPU serving"));metadata(serving,runtime);
  let servingScopeSelect=null;
  if(isMultiScope()||current.servingScope!==null){
    const scopeField=el("label","Serving scope");
    servingScopeSelect=buildScopeSelect("Serving scope",current.servingScope,true);
    servingScopeSelect.addEventListener("change",()=>{current.servingScope=decodeScopeOption(servingScopeSelect.value);});
    scopeField.append(servingScopeSelect);serving.append(scopeField);
  }
  const [label,input]=labelInput("Semantic query text");input.maxLength=4096;input.value=current.nativeQuery;input.addEventListener("input",()=>{current.nativeQuery=input.value;});
  const servingPredLabel=el("label","Serving property predicates (JSON)");
  const servingPredInput=el("textarea",null,{class:"predicate-input","aria-label":"Serving property predicates (JSON)",placeholder:'[{"key":"tier","op":"eq","value":"gold"}]'});
  servingPredInput.value=current.servingPredicatesDraft??"";
  servingPredInput.addEventListener("input",()=>{current.servingPredicatesDraft=servingPredInput.value;});
  servingPredLabel.append(servingPredInput);
  const servingCollapseBox=el("div",null,{class:"collapse-controls"});
  const [sCollapseByLabel,sCollapseByInput]=labelInput("Serving collapse by property",current.servingCollapseByDraft??"");
  sCollapseByInput.addEventListener("input",()=>{current.servingCollapseByDraft=sCollapseByInput.value;});
  const [sCollapseMaxLabel,sCollapseMaxInput]=labelInput("Serving max per group (1–100)",current.servingMaxPerGroupDraft??"1");
  sCollapseMaxInput.type="number";sCollapseMaxInput.min="1";sCollapseMaxInput.max="100";
  sCollapseMaxInput.addEventListener("input",()=>{current.servingMaxPerGroupDraft=sCollapseMaxInput.value;});
  servingCollapseBox.append(sCollapseByLabel,sCollapseMaxLabel);
  const graphArmRow=el("label",null,{class:"checkbox-row"});
  const graphArmInput=el("input",null,{type:"checkbox","aria-label":"Use graph arm"});
  graphArmInput.checked=!!current.servingUseGraphArm;
  graphArmInput.addEventListener("change",()=>{current.servingUseGraphArm=graphArmInput.checked;});
  graphArmRow.append(graphArmInput,el("span","Use graph arm (populates graph_frontier when enabled)"));

  const advanced=el("details",null,{class:"serving-advanced"});
  advanced.append(el("summary","Serving view, filter, graph options & sidecars"));
  current.servingFilter=current.servingFilter??{};
  current.servingView=current.servingView??{};
  const advInputs=[];
  const srvViewBoxes={};
  for(const [key,lbl] of [["include_superseded","Serving include superseded"],["include_inactive","Serving include inactive"],["include_out_of_window","Serving include out of window"]]){
    const row=el("label",null,{class:"checkbox-row"});
    const cb=el("input",null,{type:"checkbox","aria-label":lbl});
    cb.checked=!!current.servingView[key];
    cb.addEventListener("change",()=>{current.servingView[key]=cb.checked;});
    row.append(cb,el("span",lbl));
    advanced.append(row);
    srvViewBoxes[key]=cb;advInputs.push(cb);
  }
  const [sValidLabel,sValidInput]=labelInput("Serving valid at epoch seconds",current.servingView.valid_as_of??"");
  sValidInput.addEventListener("input",()=>{current.servingView.valid_as_of=sValidInput.value;});
  advanced.append(sValidLabel);advInputs.push(sValidInput);
  const srvFilterInputs={};
  for(const [key,lbl] of [["kind","Serving kind filter"],["source_type","Serving source type filter"],["status","Serving status filter"],["created_after","Serving created after epoch seconds"]]){
    const [n,inp]=labelInput(lbl,current.servingFilter[key]??"");
    inp.addEventListener("input",()=>{current.servingFilter[key]=inp.value;});
    advanced.append(n);srvFilterInputs[key]=inp;advInputs.push(inp);
  }
  const [sAttrKLabel,sAttrKInput]=labelInput("Serving filter attribute name",current.servingFilter.attr_name??"");
  sAttrKInput.addEventListener("input",()=>{current.servingFilter.attr_name=sAttrKInput.value;});
  const [sAttrVLabel,sAttrVInput]=labelInput("Serving filter attribute value",current.servingFilter.attr_value??"");
  sAttrVInput.addEventListener("input",()=>{current.servingFilter.attr_value=sAttrVInput.value;});
  advanced.append(sAttrKLabel,sAttrVLabel);advInputs.push(sAttrKInput,sAttrVInput);

  const gSeedLabel=el("label","Graph seed mode");
  const gSeedSelect=el("select",null,{"aria-label":"Graph seed mode"});
  for(const [val,txt] of [["graph_fts","graph_fts"],["fused_top_k","fused_top_k"],["both","both"]])gSeedSelect.append(el("option",txt,{value:val}));
  gSeedSelect.value=current.servingGraphSeed??"graph_fts";
  gSeedSelect.addEventListener("change",()=>{current.servingGraphSeed=gSeedSelect.value;});
  gSeedLabel.append(gSeedSelect);
  const [gSeedKLabel,gSeedKInput]=labelInput("Graph seed K (1–100)",String(current.servingGraphSeedK??"10"));
  gSeedKInput.type="number";gSeedKInput.min="1";gSeedKInput.max="100";
  gSeedKInput.addEventListener("input",()=>{current.servingGraphSeedK=gSeedKInput.value;});
  const [gKindsLabel,gKindsInput]=labelInput("Graph edge kinds (comma-separated)",current.servingGraphEdgeKinds??"");
  gKindsInput.addEventListener("input",()=>{current.servingGraphEdgeKinds=gKindsInput.value;});
  const gPredLabel=el("label","Graph edge predicates (JSON)");
  const gPredInput=el("textarea",null,{class:"predicate-input","aria-label":"Graph edge predicates (JSON)",placeholder:'[{"key":"weight","op":"gte","value":1}]'});
  gPredInput.value=current.servingGraphEdgePredicatesDraft??"";
  gPredInput.addEventListener("input",()=>{current.servingGraphEdgePredicatesDraft=gPredInput.value;});
  gPredLabel.append(gPredInput);
  advanced.append(gSeedLabel,gSeedKLabel,gKindsLabel,gPredLabel);
  advInputs.push(gSeedSelect,gSeedKInput,gKindsInput,gPredInput);

  const snipRow=el("label",null,{class:"checkbox-row"});
  const snipInput=el("input",null,{type:"checkbox","aria-label":"Include snippets"});
  snipInput.checked=!!current.servingIncludeSnippets;
  snipInput.addEventListener("change",()=>{current.servingIncludeSnippets=snipInput.checked;});
  snipRow.append(snipInput,el("span","Include snippets"));
  const hintsRow=el("label",null,{class:"checkbox-row"});
  const hintsInput=el("input",null,{type:"checkbox","aria-label":"Include hints"});
  hintsInput.checked=!!current.servingIncludeHints;
  hintsInput.addEventListener("change",()=>{current.servingIncludeHints=hintsInput.checked;});
  hintsRow.append(hintsInput,el("span","Include hints (inspects degradations, not soft_fallback)"));
  advanced.append(snipRow,hintsRow);
  advInputs.push(snipInput,hintsInput);

  const servingFeedback=el("div",null,{role:"status","aria-label":"Serving query feedback"});
  if(current.servingFeedback)servingFeedback.append(el("p",current.servingFeedback));
  async function executeServing(){
    const parsedPreds=parsePredicateDraft(servingPredInput.value);
    if(!parsedPreds.ok){
      current.servingFeedback=parsedPreds.message;
      servingFeedback.replaceChildren(el("p",current.servingFeedback));return;
    }
    const parsedGraphPreds=parsePredicateDraft(gPredInput.value);
    if(!parsedGraphPreds.ok){
      current.servingFeedback=`Graph edge predicates: ${parsedGraphPreds.message}`;
      servingFeedback.replaceChildren(el("p",current.servingFeedback));return;
    }
    const filterObj={};
    for(const [k,inp] of Object.entries(srvFilterInputs))if(inp.value)filterObj[k]=inp.value;
    if(sAttrKInput.value||sAttrVInput.value)filterObj.attributes=[[sAttrKInput.value,sAttrVInput.value]];
    const viewObj={};
    for(const [k,cb] of Object.entries(srvViewBoxes))if(cb.checked)viewObj[k]=true;
    if(sValidInput.value.trim())viewObj.valid_as_of=sValidInput.value.trim();
    let collapseObj=null;
    if(sCollapseByInput.value.trim()){
      const parsedMax=parseBoundedInt(sCollapseMaxInput.value,1,100,1,"Serving max per group");
      if(!parsedMax.ok){
        current.servingFeedback=parsedMax.message;
        servingFeedback.replaceChildren(el("p",current.servingFeedback));return;
      }
      collapseObj={collapse_by:sCollapseByInput.value.trim(),max_per_group:parsedMax.value};
    }
    const edgeKinds=gKindsInput.value.trim()?gKindsInput.value.split(",").map(s=>s.trim()).filter(Boolean):[];
    const parsedSeedK=parseBoundedInt(gSeedKInput.value,1,100,10,"Graph seed K");
    if(!parsedSeedK.ok){
      current.servingFeedback=parsedSeedK.message;
      servingFeedback.replaceChildren(el("p",current.servingFeedback));return;
    }
    const graphSeedKVal=parsedSeedK.value;
    const hasGraphOpts=gSeedSelect.value!=="graph_fts"||graphSeedKVal!==10||edgeKinds.length>0||parsedGraphPreds.value.length>0;
    const graphOptsObj=hasGraphOpts?{graph_seed:gSeedSelect.value,graph_seed_k:graphSeedKVal,graph_edge_kinds:edgeKinds,graph_edge_predicates:parsedGraphPreds.value}:null;
    const rawServingLimit=(typeof current.servingLimit==="number"||typeof current.servingLimit==="string")&&current.servingLimit!==""?Number(current.servingLimit):NaN;
    const servingLimit=Number.isInteger(rawServingLimit)?Math.min(50,Math.max(1,rawServingLimit)):10;
    const req={
      op:"serving",query:input.value,limit:servingLimit,
      ...(current.servingScope!==null?{scope:current.servingScope}:{}),
      ...(parsedPreds.value.length?{property_predicates:parsedPreds.value}:{}),
      ...(Object.keys(filterObj).length?{filter:filterObj}:{}),
      ...(Object.keys(viewObj).length?{view:viewObj}:{}),
      ...(collapseObj?{collapse:collapseObj}:{}),
      use_graph_arm:!!current.servingUseGraphArm,
      ...(graphOptsObj?{graph_options:graphOptsObj}:{}),
      ...(snipInput.checked?{include_snippets:true}:{}),
      ...(hintsInput.checked?{include_hints:true}:{}),
    };
    const token=++navigation,accept=()=>view===current&&navigation===token;
    let data;
    try{data=await api(req,true,accept,{localFailureCodes:["invalid_range","unsupported_constraint"]});}
    catch(error){if(error.silent||!accept())return;current.servingFeedback=`Operation did not complete (${error.message}${formatValidationSuffix(error)}). Previous results retain their original request.`;if(servingFeedback.isConnected)servingFeedback.replaceChildren(el("p",current.servingFeedback));else render();return;}
    if(!accept())return;
    current.servingFeedback=null;
    scrubDOM(current.workspace);current.returnFocus=null;current.data=data;current.lastRequest=req;current.workspace=null;render();
  }
  const runQuery=button("Run native hybrid search",executeServing,{type:"button"});
  runQuery.disabled=runtime.dense_query!=="available";
  for(const ctrl of [input,servingPredInput,sCollapseByInput,sCollapseMaxInput,graphArmInput,...advInputs])ctrl.disabled=runQuery.disabled;
  if(servingScopeSelect)servingScopeSelect.disabled=runQuery.disabled;
  serving.append(label,servingPredLabel,servingCollapseBox,graphArmRow,advanced,servingFeedback,runQuery);
  serving.addEventListener("submit",event=>{event.preventDefault();if(!runQuery.disabled)run(executeServing);});
  panel.append(serving);
  if(current.lastRequest&&(current.lastRequest.op==="neighborhood"||current.lastRequest.op==="serving"))pinControls(panel,current,current.data);
  if(current.lastRequest?.op==="vector_stage_compare"){
    renderVectorStageCompare(panel,current.data,execute);
    renderExportBar(panel, current, {
      mode: "handles",
      title: "Export vector comparison results",
      buttonLabel: "Export results",
      getHandles: () =>
        dedupeExportHandles(
          [
            ...(current.data?.exact_neighbors ?? []),
            ...(current.data?.binary_shortlist ?? []),
          ],
          500,
        ),
    });
  }else if(current.lastRequest?.op==="neighborhood"){
    const data=current.data,results=el("section",null,{class:"vector-results","aria-label":"Stored L2 neighborhood"});results.append(el("h3","Stored L2 neighborhood"),el("p","Stored uncentered f32 L2 distance · lower is nearer · nearest within the compared population"));
    const maximum=Math.max(1,...data.items.map(item=>Number(item.distance)));
    for(const item of data.items){const card=el("article",null,{class:"vector-hit"});const name=item.origin?.targets?.[0]?.record.logical_id??`vector row ${item.vector_rowid}`;
      card.append(el("h4",name),el("p",`Rank ${item.rank} · Distance: ${item.distance}`),el("meter",item.distance,{min:0,max:maximum,value:item.distance,"aria-label":`Stored L2 distance to ${name}: ${item.distance}`}));vectorOrigins(card,item);results.append(card);
    }
    if(!data.items.length)results.append(el("p","No policy-visible compatible vector was compared in this window."));
    renderExportBar(results, current, {
      mode: "handles",
      title: "Export vector neighborhood results",
      buttonLabel: "Export results",
      getHandles: () => dedupeExportHandles(data.items ?? [], 500),
    });
    results.append(el("pre",JSON.stringify({request:data.request,seed:data.seed,scope:data.scope,context:data.context},null,2),{class:"vector-context"}));panel.append(results);
  }else if(current.lastRequest?.op==="serving"){
    const data=current.data,results=el("section",null,{class:"serving-results","aria-label":"Native hybrid results"});results.append(el("h3","Native hybrid results"),el("p",`${data.scope.score_family} · native scores higher is better · dense stage distances ${data.scope.dense_stage_distances}`));
    const qc=data.query_context??{};
    const sfSummary=formatSoftFallback(qc.soft_fallback);
    if(sfSummary){
      results.append(el("p",sfSummary,{class:"soft-fallback-banner","data-testid":"serving-soft-fallback",role:"status"}));
    }
    if(qc.grouping&&typeof qc.grouping==="object"){
      const gBox=el("section",null,{class:"grouping-summary","aria-label":"Grouping diagnostics","data-testid":"serving-grouping"});
      gBox.append(el("h4","Grouping diagnostics"),el("p",formatGroupingSummary(qc.grouping)));
      results.append(gBox);
    }
    if(Array.isArray(qc.hints)){
      const hBox=el("section",null,{class:"hints-summary","aria-label":"Search hints","data-testid":"serving-hints"});
      hBox.append(el("h4","Search hints (derived from degradations, not soft_fallback)"));
      if(!qc.hints.length)hBox.append(el("p","No hints emitted.",{class:"muted"}));
      else for(const h of qc.hints)hBox.append(el("p",`${h.action} · ${h.reason}${h.arm?` · arm ${h.arm}`:""}${h.cause?` · cause ${h.cause}`:""}${h.mode?` · mode ${h.mode}`:""}${h.limit!=null?` · limit ${h.limit}`:""}`));
      results.append(hBox);
    }
    const timingsBox=el("section",null,{class:"timings-summary","aria-label":"Stage timings"});
    timingsBox.append(el("h4","Stage timings (ms)"));
    if(qc.timings_ms&&typeof qc.timings_ms==="object"){
      metricsList(timingsBox,Object.entries(qc.timings_ms).map(([k,v])=>[k,typeof v==="number"&&Number.isFinite(v)?v.toFixed(3):String(v)]));
    }else{
      timingsBox.append(el("p","unavailable",{class:"muted"}));
    }
    results.append(timingsBox);
    const frontierBox=el("section",null,{class:"graph-frontier-summary","aria-label":"Graph frontier"});
    frontierBox.append(el("h4","Graph frontier"));
    if(qc.graph_frontier&&typeof qc.graph_frontier==="object"){
      const gf=qc.graph_frontier;
      metricsList(frontierBox,[
        ["seeds_considered",String(gf.seeds_considered)],
        ["seeds_resolved",String(gf.seeds_resolved)],
        ["frontier_nonempty",String(gf.frontier_nonempty)],
        ["graph_candidates_emitted",String(gf.graph_candidates_emitted)],
        ["bound_reached",String(gf.bound_reached)],
      ]);
    }else{
      const graphRequested=Boolean(data.request?.use_graph_arm||qc.graph_requested);
      frontierBox.append(el("p",graphRequested?"unavailable (graph arm requested)":"not requested (use_graph_arm: false)",{class:"muted"}));
    }
    results.append(frontierBox);
    for(const item of data.items){
      const card=el("article",null,{class:"serving-hit"});
      card.append(el("h4",item.native_id?.value??`${item.class} cursor ${item.write_cursor}`),el("p",`Native rank ${item.rank} · ${data.scope.score_family} score ${item.score}`),el("pre",JSON.stringify(item.evidence,null,2),{class:"serving-evidence"}),el("pre",item.payload.text));
      if(item.snippet?.state==="available"){
        const snippet=el("pre",null,{class:"native-snippet"});highlightNative(snippet,item.snippet);card.append(snippet);
      }
      card.append(button("Copy observed result payload",()=>copyLexical(current,item.payload.text)));vectorOrigins(card,item);results.append(card);
    }
    if(!data.items.length)results.append(el("p","No native result returned within this query's limits and disclosure policy."));
    renderExportBar(results, current, {
      mode: "handles",
      title: "Export hybrid search results",
      buttonLabel: "Export results",
      getHandles: () => dedupeExportHandles(data.items ?? [], 500),
    });
    results.append(el("pre",JSON.stringify({request:data.request,query_context:data.query_context,scope:data.scope,context:data.context},null,2),{class:"serving-context"}));panel.append(results);
  }
  scope(panel,current.data);
  for(const data of new Set([current.source,current.data]))bind(data,()=>{if(current.source!==data&&current.data!==data)return;scrubDOM(current.workspace);current.workspace=null;if(view===current)queueMicrotask(()=>{if(view===current)render();});});
}

function releaseObservation(data) {
  if (!data?.observation || Object.values(pins).some(slot=>slot.id===data.observation)) return;
  const item = observations.get(data.observation);
  observations.delete(data.observation);
  evict(data, item);
}
function asOfFromRequest(request) {
  if (request?.as_of_write_cursor != null)
    return { mode: "write_cursor", value: String(request.as_of_write_cursor) };
  if (request?.as_of_epoch_ms != null)
    return { mode: "epoch_ms", value: String(request.as_of_epoch_ms) };
  if (request?.as_of?.mode === "write_cursor" && request.as_of.requested_as_of_write_cursor != null)
    return { mode: "write_cursor", value: String(request.as_of.requested_as_of_write_cursor) };
  if (request?.as_of?.mode === "epoch_ms" && request.as_of.requested_as_of_epoch_ms != null)
    return { mode: "epoch_ms", value: String(request.as_of.requested_as_of_epoch_ms) };
  return { mode: "current", value: "" };
}
function validateAsOfInput(mode, raw) {
  const text = String(raw ?? "").trim();
  if (mode === "current") return { ok: true, payload: {} };
  if (mode === "write_cursor") {
    if (!/^(0|[1-9]\d*)$/.test(text))
      return {
        ok: false,
        message:
          "Invalid snapshot write cursor: enter a canonical non-negative 64-bit integer.",
      };
    if (BigInt(text) > 18446744073709551615n)
      return {
        ok: false,
        message: "Invalid snapshot write cursor: exceeds maximum 64-bit unsigned integer.",
      };
    return { ok: true, payload: { as_of_write_cursor: text } };
  }
  if (mode === "epoch_ms") {
    if (!/^(0|-?[1-9]\d*)$/.test(text))
      return {
        ok: false,
        message: "Invalid snapshot commit time (ms): enter a canonical signed 64-bit integer.",
      };
    const v = BigInt(text);
    if (v < -9223372036854775808n || v > 9223372036854775807n)
      return {
        ok: false,
        message: "Invalid snapshot commit time (ms): exceeds 64-bit signed integer range.",
      };
    return { ok: true, payload: { as_of_epoch_ms: text } };
  }
  return { ok: false, message: "Invalid snapshot mode." };
}
function stripAsOf(request) {
  const next = { ...request };
  delete next.as_of_write_cursor;
  delete next.as_of_epoch_ms;
  return next;
}
function renderGraphProperties(parent, label, inlineProps, hydratedRecord) {
  if (inlineProps && typeof inlineProps === "object" && Object.keys(inlineProps).length > 0) {
    parent.append(el("h5", label));
    const dl = el("dl", null, { class: "graph-properties" });
    for (const [k, v] of Object.entries(inlineProps)) {
      dl.append(
        el("dt", k),
        el("dd", v === null ? "null" : v === "" ? "Empty string" : String(v)),
      );
    }
    parent.append(dl);
  } else if (
    hydratedRecord?.properties_status === "available" &&
    hydratedRecord.properties_bytes !== null &&
    hydratedRecord.properties_bytes !== undefined &&
    hydratedRecord.properties !== null
  ) {
    parent.append(
      el("h5", label),
      el(
        "pre",
        hydratedRecord.properties === "" ? "Empty string" : String(hydratedRecord.properties),
        { class: "graph-properties" },
      ),
    );
  } else if (hydratedRecord?.properties_status === "refused") {
    parent.append(el("p", `${label}: refused (erasure-pending)`, { class: "muted" }));
  }
}
async function openGraph(handle) {
  const current=view, focus=document.activeElement, token=++navigation;
  const record=current?.data?.record;
  const seedClass=record?.class??null;
  const expanded=seedClass==="node"?[handle]:[];
  const request={op:"graph",handle,direction:"both",kind:null,depth:3,expanded};
  const data=await api(request,true,()=>token===navigation);
  remember(current,focus);
  view={kind:"graph",handle,seedClass,seedExpanded:expanded.length>0,data,request,asOfDraft:{mode:"current",value:""},edgePredicatesDraft:"",targetPredicatesDraft:"",resultLimitDraft:"50",graphFeedback:null,selected:data.seed.key,native:null,expansions:new Map(expanded.map(h=>[data.seed.key,h]))};render();
}
async function openInvestigation(handle) {
  const current=view, focus=document.activeElement, token=++navigation;
  const data=await api({op:"investigate",handle},true,()=>token===navigation);
  remember(current,focus);view={kind:"investigation",handle,data};render();
}
function svgElement(tag,attrs={},text) {
  const node=document.createElementNS("http://www.w3.org/2000/svg",tag);
  for(const [name,value] of Object.entries(attrs))node.setAttribute(name,String(value));
  if(text!==undefined)node.textContent=text;
  return node;
}
function graphName(record) { return record.logical_id ?? `${record.class} cursor ${record.write_cursor}`; }
function graphLabel(value,limit) {const chars=Array.from(String(value));return chars.length>limit?chars.slice(0,limit).join("")+"…":String(value);}
async function updateGraph(current,request,owners=current.expansions,seedExpanded=current.seedExpanded) {
  const token=++navigation;
  const data=await api(request,true,()=>token===navigation&&view===current);
  const old=current.data, oldNative=current.native,oldWorkspace=current.workspace,focused=document.activeElement?.textContent;
  const oldSeedKey=old?.seed?.key;
  const nextExpansions=new Map([...owners].filter(([key])=>data.nodes.some(record=>record.key===key)));
  if(((seedExpanded&&current.seedClass==="node")||(oldSeedKey&&owners.has(oldSeedKey)))&&data.seed?.key&&data.nodes.some(record=>record.key===data.seed.key)&&!nextExpansions.has(data.seed.key))
    nextExpansions.set(data.seed.key,data.seed.handle);
  current.seedExpanded=seedExpanded;
  current.expansions=nextExpansions;
  const nextExpanded=[...current.expansions.values()];
  if(seedExpanded&&current.seedClass==="node"&&!nextExpansions.has(data.seed?.key)&&current.handle&&!nextExpanded.includes(current.handle))
    nextExpanded.push(current.handle);
  current.data=data;current.request={...request,expanded:nextExpanded};current.asOfDraft=asOfFromRequest(current.request);current.graphFeedback=null;current.workspace=null;current.native=null;current.returnFocus=null;
  scrubDOM(oldWorkspace);
  if(![...data.nodes,...data.edges].some(v=>v.key===current.selected))current.selected=data.seed.key;
  releaseObservation(old);releaseObservation(oldNative);render();
  const alternate={"Collapse selected node":"Expand selected node","Expand selected node":"Collapse selected node"};
  const buttons=[...current.workspace.querySelectorAll("button")];
  (buttons.find(b=>b.textContent===focused&&!b.disabled)??buttons.find(b=>b.textContent===alternate[focused]&&!b.disabled)??buttons.find(b=>b.dataset.graphKey===current.selected))?.focus();
}
function renderGraph() {
  const current=view,{panel:host}=shell();
  if(current.workspace){current.workspace.firstElementChild.replaceWith(host.firstElementChild);host.replaceWith(current.workspace);return;}
  const panel=host,owner=current.data;current.workspace=panel;
  panel.append(el("h2","Stored directed graph"));
  const seedRecord=[...owner.nodes,...owner.edges].find(r=>r.key===owner.seed?.key)??owner.nodes[0]??owner.edges[0];
  if(seedRecord?.scope!==undefined&&(isMultiScope()||seedRecord.scope!=="")){
    panel.append(el("p",`Scope: ${scopeLabel(seedRecord.scope)}`,{class:"graph-scope muted"}));
  }
  panel.append(el("p","Stored relations · arrows show direction · layout has no metric meaning. Diagram labels are previews; exact identities are available through the list and detail. Expansion and filters create a separate read observation."));
  const form=el("div",null,{class:"graph-filters"});
  const label=el("label","Graph direction"),direction=el("select",null,{"aria-label":"Graph direction"});
  for(const [v,text] of [["both","Both"],["outgoing","Outgoing"],["incoming","Incoming"]])direction.append(el("option",text,{value:v}));
  direction.value=current.request.direction;label.append(direction);
  const [kindLabel,kind]=labelInput("Edge kind filter",current.request.kind??"");
  const initialAsOf=current.asOfDraft??asOfFromRequest(current.request);
  const snapLabel=el("label","Snapshot"),snapshotMode=el("select",null,{"aria-label":"Snapshot"});
  for(const [v,text] of [["current","Current"],["write_cursor","At write cursor"],["epoch_ms","At commit time (ms)"]])snapshotMode.append(el("option",text,{value:v}));
  snapshotMode.value=initialAsOf.mode;snapLabel.append(snapshotMode);
  const [snapValLabel,snapshotInput]=labelInput("Snapshot value",initialAsOf.value??"");
  snapshotInput.setAttribute("aria-label","Snapshot value");
  snapshotInput.disabled=snapshotMode.value==="current";
  const edgePredLabel=el("label","Edge predicates (JSON)");
  const edgePredInput=el("textarea",null,{class:"predicate-input","aria-label":"Edge predicates (JSON)",placeholder:'[{"key":"priority","op":"gte","value":3}]'});
  edgePredInput.value=current.edgePredicatesDraft??"";
  edgePredLabel.append(edgePredInput);
  const targetPredLabel=el("label","Target predicates (JSON)");
  const targetPredInput=el("textarea",null,{class:"predicate-input","aria-label":"Target predicates (JSON)",placeholder:'[{"key":"tier","op":"in","values":["gold","silver"]}]'});
  targetPredInput.value=current.targetPredicatesDraft??"";
  targetPredLabel.append(targetPredInput);
  const [limitLabel,limitInput]=labelInput("Native page size (1–50)",current.resultLimitDraft??"50");
  limitInput.type="number";limitInput.min="1";limitInput.max="50";limitInput.setAttribute("aria-label","Native page size (1–50)");
  const graphFeedback=el("div",null,{role:"status","aria-label":"Graph query feedback",class:"graph-feedback"});
  if(current.graphFeedback)graphFeedback.append(el("p",current.graphFeedback));
  const syncDraft=()=>{
    snapshotInput.disabled=snapshotMode.value==="current";
    current.asOfDraft={mode:snapshotMode.value,value:snapshotInput.value};
    current.edgePredicatesDraft=edgePredInput.value;
    current.targetPredicatesDraft=targetPredInput.value;
    current.resultLimitDraft=limitInput.value;
    if(snapshotMode.value==="current"){current.graphFeedback=null;graphFeedback.replaceChildren();}
  };
  snapshotMode.addEventListener("change",syncDraft);
  snapshotInput.addEventListener("input",syncDraft);
  edgePredInput.addEventListener("input",()=>{current.edgePredicatesDraft=edgePredInput.value;});
  targetPredInput.addEventListener("input",()=>{current.targetPredicatesDraft=targetPredInput.value;});
  limitInput.addEventListener("input",()=>{current.resultLimitDraft=limitInput.value;});
  form.append(
    label,
    kindLabel,
    snapLabel,
    snapValLabel,
    edgePredLabel,
    targetPredLabel,
    limitLabel,
    el("p","Optional F3 graph predicates (JSON arrays). Browser JSON.parse supports exact integers within ±(2^53 - 1); direct /api preserves full i64.",{class:"muted"}),
    button("Apply graph filters",()=>{
      const checked=validateAsOfInput(snapshotMode.value,snapshotInput.value);
      if(!checked.ok){
        current.graphFeedback=checked.message;
        graphFeedback.replaceChildren(el("p",checked.message));
        return;
      }
      current.graphFeedback=null;
      graphFeedback.replaceChildren();
      const baseReq=stripAsOf(current.request);
      const expanded=Array.isArray(baseReq.expanded)?[...baseReq.expanded]:[];
      if(current.seedExpanded&&current.seedClass==="node"&&!current.expansions.has(current.data?.seed?.key)&&current.handle&&!expanded.includes(current.handle))
        expanded.push(current.handle);
      return updateGraph(current,{...baseReq,...checked.payload,direction:direction.value,kind:kind.value||null,expanded});
    }),
    button("Refresh this view",()=>updateGraph(current,current.request)),
    graphFeedback,
  );
  panel.append(form);
  pinControls(panel,current,owner);
  const records=[...owner.nodes,...owner.edges];
  const selected=()=>records.find(v=>v.key===current.selected);
  const controls=el("div",null,{class:"actions"});
  const open=button("Open selected record",async()=>{const record=selected();if(record)await openDetail(record.handle);});
  const investigate=button("Investigate selected record",async()=>{const record=selected();if(record)await openInvestigation(record.handle);});
  const expand=button("Expand selected node",()=>{const record=selected();if(!record)return;const owners=new Map(current.expansions);if(owners.size>=100)throw Error("Expansion owner limit reached; collapse first.");owners.set(record.key,record.handle);const seedExpanded=record.key===current.data?.seed?.key?true:current.seedExpanded;return updateGraph(current,{...current.request,expanded:[...owners.values()]},owners,seedExpanded);});
  const collapse=button("Collapse selected node",()=>{const record=selected();if(!record)return;const owners=new Map(current.expansions);owners.delete(record.key);const seedExpanded=record.key===current.data?.seed?.key?false:current.seedExpanded;return updateGraph(current,{...current.request,expanded:[...owners.values()]},owners,seedExpanded);});
  const native=button("Run native graph traversal",async()=>{
    const record=selected();
    const targetHandle=record?.handle??(current.seedClass==="node"?(owner.seed?.handle??current.handle):null);
    if(!targetHandle)return;
    const checked=validateAsOfInput(snapshotMode.value,snapshotInput.value);
    if(!checked.ok){
      current.graphFeedback=checked.message;
      graphFeedback.replaceChildren(el("p",checked.message));
      return;
    }
    const edgeParsed=parsePredicateDraft(edgePredInput.value);
    if(!edgeParsed.ok){
      current.graphFeedback=`Edge predicates: ${edgeParsed.message}`;
      graphFeedback.replaceChildren(el("p",current.graphFeedback));
      return;
    }
    const targetParsed=parsePredicateDraft(targetPredInput.value);
    if(!targetParsed.ok){
      current.graphFeedback=`Target predicates: ${targetParsed.message}`;
      graphFeedback.replaceChildren(el("p",current.graphFeedback));
      return;
    }
    const rawLimit=String(limitInput.value??"").trim();
    const parsedLimit=rawLimit===""?50:Number(rawLimit);
    if(!Number.isInteger(parsedLimit)||parsedLimit<1||parsedLimit>50){
      current.graphFeedback="Native page size must be an integer between 1 and 50.";
      graphFeedback.replaceChildren(el("p",current.graphFeedback));
      return;
    }
    current.graphFeedback=null;
    graphFeedback.replaceChildren();
    const token=++navigation;
    const accept=()=>token===navigation&&view===current&&current.data===owner;
    let data;
    try{
      data=await api(
        {
          op:"graph_serving",
          handle:targetHandle,
          direction:current.request.direction,
          kind:current.request.kind,
          depth:current.request.depth,
          ...checked.payload,
          edge_predicates:edgeParsed.value,
          target_predicates:targetParsed.value,
          result_limit:parsedLimit,
        },
        true,
        accept,
        {localFailureCodes:["invalid_range","unsupported_constraint"]},
      );
    }catch(error){
      if(error.silent||!accept())return;
      current.graphFeedback=`Operation did not complete (${error.message}${formatValidationSuffix(error)}).`;
      if(graphFeedback.isConnected)graphFeedback.replaceChildren(el("p",current.graphFeedback));
      else render();
      return;
    }
    const old=current.native,oldWorkspace=current.workspace;current.native=data;current.workspace=null;current.returnFocus=null;scrubDOM(oldWorkspace);releaseObservation(old);render();
    [...current.workspace.querySelectorAll("button")].find(b=>b.textContent==="Run native graph traversal")?.focus();
  });
  controls.append(open,investigate,expand,collapse,native);panel.append(controls);
  const selection=el("p",null,{class:"graph-selection","aria-live":"polite"});panel.append(selection);
  const svg=svgElement("svg",{class:"stored-graph",viewBox:"0 0 1100 760",role:"img","aria-label":"Directed stored graph; use synchronized relationship buttons for keyboard actions"});
  const defs=svgElement("defs"),marker=svgElement("marker",{id:`arrow-${owner.observation}`,viewBox:"0 0 10 10",refX:9,refY:5,markerWidth:7,markerHeight:7,orient:"auto-start-reverse"});marker.append(svgElement("path",{d:"M 0 0 L 10 5 L 0 10 z"}));defs.append(marker);svg.append(defs);
  const positions=new Map(),live=new Set(owner.nodes.map(record=>record.key));
  current.layout=new Map([...(current.layout??[])].filter(([key])=>live.has(key)));
  const used=new Set(current.layout.values());
  for(const record of owner.nodes)if(!current.layout.has(record.key)){let slot=0;while(used.has(slot))slot++;current.layout.set(record.key,slot);used.add(slot);}
  for(const [key,slot] of current.layout)positions.set(key,{x:140+(slot%4)*240,y:90+Math.floor(slot/4)*120});
  const nodeBottom=Math.max(500,...[...positions.values()].map(p=>p.y+100));
  if(owner.nodes.length>12)svg.classList.add("dense");
  const anchors=new Map();
  function endpoint(value) {
    if(value.resolution==="one"&&value.targets.length===1&&positions.has(value.targets[0]))return positions.get(value.targets[0]);
    // This anchor represents an unresolved logical reference, never a selected revision.
    const id=value.key;
    if(!anchors.has(id)){const index=anchors.size;anchors.set(id,{x:140+(index%4)*240,y:nodeBottom+40+Math.floor(index/4)*60,value});}
    return anchors.get(id);
  }
  const list=el("section",null,{"aria-label":"Graph relationships",class:"graph-relationships"});list.append(el("h3","Synchronized relationships"));
  let row=0;
  function select(record,focus=false) {
    current.selected=record.key;for(const label of svg.querySelectorAll("[data-graph-label]"))label.classList.toggle("active",label.dataset.graphLabel===record.key);selection.textContent=`Selected ${record.class}: ${graphName(record)} · ${record.revision_id??"no recorded revision"}`;
    for(const node of panel.querySelectorAll("[data-graph-key]")){const active=node.dataset.graphKey===record.key;node.classList.toggle("selected",active);if(node.tagName==="BUTTON"){node.setAttribute("aria-pressed",String(active));node.tabIndex=active?0:-1;if(active&&focus)node.focus();}}
    open.disabled=investigate.disabled=false;
    expand.disabled=collapse.disabled=native.disabled=record.class!=="node";
    const nodeExpanded=current.expansions.has(record.key);
    if(record.class==="node"){expand.disabled=nodeExpanded;collapse.disabled=!nodeExpanded;}
  }
  function rowButton(record,label) {
    const b=button(label,()=>select(record),{"data-graph-key":record.key,"aria-pressed":"false",tabindex:row++===0?0:-1});list.append(b);return b;
  }
  const groupCounts=new Map(),groupOrdinals=new Map();
  const placements=owner.edges.map(record=>{
    const from=endpoint(record.from),to=endpoint(record.to);
    const ends=[`${from.x}:${from.y}`,`${to.x}:${to.y}`].sort(),group=JSON.stringify(ends);
    groupCounts.set(group,(groupCounts.get(group)??0)+1);
    return {record,from,to,group,self:from===to};
  });
  placements.forEach(({record,from,to,group,self})=>{
    const ordinal=groupOrdinals.get(group)??0,total=groupCounts.get(group);groupOrdinals.set(group,ordinal+1);
    const step=Math.min(25,200/total),loopWidth=90+ordinal*step,loopHeight=100+ordinal*step;
    const first=`${from.x}:${from.y}`<`${to.x}:${to.y}`?from:to,last=first===from?to:from;
    const length=Math.hypot(last.x-first.x,last.y-first.y)||1;
    const offset=50+(ordinal-(total-1)/2)*Math.min(45,480/Math.max(1,total-1));
    const cx=(from.x+to.x)/2-(last.y-first.y)/length*offset,cy=(from.y+to.y)/2+(last.x-first.x)/length*offset;
    const d=self?`M ${from.x} ${from.y-18} C ${from.x+loopWidth} ${from.y-loopHeight},${from.x-loopWidth} ${from.y-loopHeight},${from.x-8} ${from.y-18}`:`M ${from.x} ${from.y} Q ${cx} ${cy},${to.x} ${to.y}`;
    const path=svgElement("path",{d,class:"graph-edge","data-graph-key":record.key,"marker-end":`url(#arrow-${owner.observation})`});path.addEventListener("click",()=>select(record,true));svg.append(path);
    const label=svgElement("text",{x:self?from.x:(from.x+to.x+2*cx)/4,y:self?from.y-loopHeight*0.75:(from.y+to.y+2*cy)/4,class:"graph-kind","data-graph-label":record.key},graphLabel(record.kind??"unknown kind",24));svg.append(label);
    rowButton(record,`Select edge ${graphName(record)}`);
    list.append(el("p",`${record.from.identity} → ${record.to.identity} · ${record.kind??"unknown kind"} · endpoints ${record.from.resolution}/${record.to.resolution} · ${record.revision_id??"no recorded revision"}`));
  });
  for(const anchor of anchors.values()){const g=svgElement("g");g.append(svgElement("rect",{x:anchor.x-45,y:anchor.y-12,width:100,height:30,rx:4,class:"graph-unresolved"}),svgElement("text",{x:anchor.x,y:anchor.y+7,"text-anchor":"middle"},`${graphLabel(anchor.value.identity,14)} (${anchor.value.resolution})`));svg.append(g);}
  for(const record of owner.nodes){
    const pos=positions.get(record.key),g=svgElement("g",{"data-graph-key":record.key,class:"graph-node"});g.append(svgElement("circle",{cx:pos.x,cy:pos.y,r:22}),svgElement("text",{x:pos.x,y:pos.y+38,"text-anchor":"middle"},`${graphLabel(graphName(record),20)} · ${graphLabel(record.revision_id??record.write_cursor,14)}`));g.addEventListener("click",()=>select(record,true));svg.append(g);
    rowButton(record,`Select node ${graphName(record)} cursor ${record.write_cursor} ${record.revision_id??"no recorded revision"}`);
  }
  list.addEventListener("keydown",event=>{
    if(!["ArrowDown","ArrowUp","Home","End"].includes(event.key))return;
    const rows=[...list.querySelectorAll("button")],at=rows.indexOf(document.activeElement);if(at<0)return;
    event.preventDefault();const index=event.key==="Home"?0:event.key==="End"?rows.length-1:(at+(event.key==="ArrowDown"?1:-1)+rows.length)%rows.length;rows[index].focus();
  });
  const viewport=el("div",null,{class:"graph-viewport",tabindex:"0","aria-label":"Scrollable graph viewport"}),camera=el("div",null,{class:"actions","aria-label":"Graph viewport controls"});
  viewport.append(svg);panel.append(camera);
  const asOfSummary=owner.scope?.as_of&&owner.scope.as_of.mode!=="current"?` Snapshot: ${owner.scope.as_of.mode} (resolved cursor ${owner.scope.as_of.resolved_as_of_write_cursor}).`:"";
  panel.append(viewport,el("p",`${owner.status}: ${owner.nodes.length} retained nodes, ${owner.edges.length} edges; ${owner.scope.examined_links} examined incident links.${asOfSummary} Endpoint resolution: ${owner.scope.endpoint_resolution_complete?"covered":"unknown/partial"}. Missing-result cause: undetermined.`,{class:"graph-summary"}),list,el("pre",JSON.stringify(owner.context,null,2),{class:"graph-context"}));
  const bounds=svg.getBBox(),width=Math.max(1100,bounds.width+80),height=Math.max(760,bounds.height+80);
  svg.setAttribute("viewBox",`${bounds.x+(bounds.width-width)/2} ${bounds.y+(bounds.height-height)/2} ${width} ${height}`);
  let zoom=current.zoom??1;
  const size=()=>{svg.style.width=`${width*zoom}px`;svg.style.height=`${height*zoom}px`;current.zoom=zoom;};
  camera.append(button("Zoom in graph",()=>{zoom=Math.min(3,zoom*1.25);size();}),button("Zoom out graph",()=>{zoom=Math.max(.35,zoom/1.25);size();}),button("Fit graph width",()=>{zoom=Math.max(.35,Math.min(1,viewport.clientWidth/width));size();}),button("Readable graph scale",()=>{zoom=1;size();}),button("Show selected in graph",()=>{const pos=positions.get(current.selected);if(pos){viewport.scrollLeft=Math.max(0,pos.x*zoom-viewport.clientWidth/2);viewport.scrollTop=Math.max(0,pos.y*zoom-viewport.clientHeight/2);}viewport.scrollIntoView({block:"nearest"});viewport.focus();}));size();
  scope(panel,owner);
  if(records.length)select(selected()??records[0]);
  else {
    open.disabled=investigate.disabled=expand.disabled=collapse.disabled=true;
    native.disabled=current.seedClass!=="node";
    selection.textContent="No retained records in this snapshot.";
  }
  if(current.native&&!current.native.evicted){
    const data=current.native,qc=data.query_context??{},section=el("section",null,{class:"graph-native","aria-label":"Actual frozen graph evidence"});section.append(el("h3","Actual frozen graph evidence"),el("p","Actual selected target and terminal edge · no rank. Later origin hydration is a separate observation. Missing-result cause: undetermined."));
    const paginationBar=el("div",null,{class:"graph-pagination"});
    paginationBar.append(el("span",`Complete: ${qc.complete} · Truncation: ${qc.truncation_reason ?? "none"} · Work units: ${qc.work_units ?? 0}`));
    if(qc.next_cursor){
      paginationBar.append(button("Load next page",async()=>{
        const origReq=data.request??{};
        const seedHandle=origReq.seed_reference?.handle??current.handle;
        const origAsOf=asOfFromRequest(origReq);
        const asOfChecked=validateAsOfInput(origAsOf.mode,origAsOf.value);
        if(!asOfChecked.ok){
          current.graphFeedback=asOfChecked.message;
          graphFeedback.replaceChildren(el("p",current.graphFeedback));
          return;
        }
        const nextPayload={
          op:"graph_serving",
          handle:seedHandle,
          direction:origReq.direction??current.request.direction,
          kind:origReq.kind??null,
          depth:origReq.depth??current.request.depth,
          ...asOfChecked.payload,
          edge_predicates:Array.isArray(origReq.edge_predicates)?origReq.edge_predicates:[],
          target_predicates:Array.isArray(origReq.target_predicates)?origReq.target_predicates:[],
          ...(origReq.result_limit!==undefined?{result_limit:origReq.result_limit}:{}),
          cursor:qc.next_cursor,
        };
        const token=++navigation;
        const accept=()=>token===navigation&&view===current&&current.data===owner;
        let nextData;
        try{
          nextData=await api(nextPayload,false,accept,{localFailureCodes:["reference_expired","invalid_range","unsupported_constraint"],invalidateOnRefusal:true});
        }catch(error){
          if(error.silent||!accept())return;
          if(error.message==="reference_expired"){
            current.graphFeedback="Graph cursor expired or invalidated (for example after scope switch or database change). Run native graph traversal again from page 1.";
            current.native={...current.native,query_context:{...qc,next_cursor:null}};
            const oldWorkspace=current.workspace;
            current.workspace=null;
            scrubDOM(oldWorkspace);
            render();
            return;
          }
          current.graphFeedback=`Operation did not complete (${error.message}${formatValidationSuffix(error)}).`;
          if(graphFeedback.isConnected)graphFeedback.replaceChildren(el("p",current.graphFeedback));
          else render();
          return;
        }
        current.graphFeedback=null;
        const old=current.native,oldWorkspace=current.workspace;
        releaseObservation(old);
        observe(nextData,nextPayload);
        current.native=nextData;current.workspace=null;current.returnFocus=null;
        scrubDOM(oldWorkspace);render();
      }));
    }
    section.append(paginationBar);
    if(!data.items.length)section.append(el("p",data.query_context?.seed_absent_at_as_of?"No native graph results: seed absent at requested snapshot.":"No permitted native graph targets in this observation."));
    for(const item of data.items){
      section.append(el("h4","Original frozen target payload"),el("pre",item.payload.text,{class:"graph-native-payload"}),el("p",`${item.payload.scope} · ${item.payload.total_bytes} bytes · window complete ${item.payload.complete}`),button("Copy observed graph payload window",()=>copyLexical(current,item.payload.text)));
      renderGraphProperties(section,"Target properties",item.payload.properties,item.target);
      renderGraphProperties(section,"Terminal edge properties",item.payload.terminal_edge_properties,item.terminal_edge);
      for(const [label,record] of [["native target",item.target],["native terminal edge",item.terminal_edge]])section.append(button(`Open ${label} ${record.revision_id??graphName(record)}`,()=>openDetail(record.handle)));
      metadata(section,item.evidence);
    }
    pinControls(section,current,data,"native graph ");
    section.append(el("h4","Original request and frozen observation"),el("pre",JSON.stringify({request:data.request,...data.query_context},null,2),{class:"native-graph-context"}));scope(section,data);panel.append(section);
    bind(data,()=>{if(current.native!==data)return;section.replaceChildren(el("p","Native evidence evicted; run explicitly again."));current.native=null;});
  }
  bind(owner,()=>{if(current.data!==owner)return;scrubDOM(current.workspace);current.workspace=null;current.native=null;if(view===current)queueMicrotask(()=>{if(view===current)render();});});
}
function renderInvestigation() {
  const current=view,{panel:host}=shell();
  if(current.workspace){current.workspace.firstElementChild.replaceWith(host.firstElementChild);host.replaceWith(current.workspace);return;}
  const panel=host,data=current.data;current.workspace=panel;
  current.extraLinks=current.extraLinks??[];
  panel.append(el("h2","Provenance and retained history"),el("p","Recorded source attribution, registered dependency and retained revisions keep distinct meanings. Each navigation is a separate read; missing-result cause remains undetermined."),button("Refresh this view",refreshView),el("h3","Observed record"));metadata(panel,data.record);
  const revisions=el("section",null,{"aria-label":"Retained canonical revisions"});revisions.append(el("h3","Retained canonical revisions"),el("p",`${data.scope.history_complete?"Covered":"Partial/unknown"} · ordered by internal write cursor; no inferred causal successor.`));
  for(const record of data.revisions)revisions.append(button(`Open retained revision ${record.revision_id??`${record.class} cursor ${record.write_cursor}`}`,()=>openDetail(record.handle)),el("p",`${record.class} · ${graphName(record)} · superseded_at ${record.superseded_at??"NULL"}`));
  const links=el("section",null,{"aria-label":"Recorded investigation links"});links.append(el("h3","Recorded investigation links"));
  const linkList=el("div",null,{class:"investigation-links-list"});
  const appendInvLink=(link)=>{
    linkList.append(el("h4",link.kind.replaceAll("_"," ")),el("p",link.resolution));
    if(link.target)linkList.append(button(`Open ${link.kind.replaceAll("_"," ")} ${link.target.revision_id??graphName(link.target)}`,()=>openDetail(link.target.handle)));
    if(link.metadata)metadata(linkList,link.metadata);
  };
  for(const link of [...data.links,...current.extraLinks])appendInvLink(link);
  links.append(linkList);

  let derivedCont=current.derivedContinuation!==undefined?current.derivedContinuation:(data.scope?.derived_continuation??null);
  let depCont=current.dependentsContinuation!==undefined?current.dependentsContinuation:(data.scope?.dependents_continuation??null);
  let dependentsLoaded=current.dependentsLoaded??data.links.some(l=>l.kind==="registered_dependency_to_dependents");
  let invReason=current.investigationReason!==undefined?current.investigationReason:(data.scope?.reason??null);
  let inFlight=false;
  const reasonBox=el("div",null,{class:"muted","data-testid":"investigate-pagination-reason"});
  const pager=el("div",null,{class:"actions","aria-label":"Investigation link pagination"});
  const pagerFeedback=el("div",null,{role:"status","aria-label":"Investigation pagination feedback"});
  const renderPager=()=>{
    pager.replaceChildren();
    reasonBox.replaceChildren();
    if(invReason)reasonBox.append(el("p",`Investigation pagination note: ${invReason}.`,{class:"muted"}));
    const runPage=async(req,onSuccess)=>{
      if(inFlight)return;
      inFlight=true;
      pagerFeedback.replaceChildren();
      renderPager();
      try{
        const next=await api(req,false,()=>view===current&&current.data===data&&!data.evicted,{localFailureCodes:["invalid_range","reference_expired"]});
        if(view!==current||current.data!==data||data.evicted)return;
        onSuccess(next);
        invReason=next.scope?.reason??null;
        current.investigationReason=invReason;
      }catch(error){
        if(!error.silent&&view===current&&current.data===data&&!data.evicted){
          pagerFeedback.replaceChildren(el("p",`Could not load investigation links (${error.message}${formatValidationSuffix(error)}).`,{class:"action-error"}));
        }
      }finally{
        inFlight=false;
        if(view===current&&current.data===data&&!data.evicted)renderPager();
      }
    };
    if(derivedCont){
      const b=button(inFlight?"Loading derived links…":"Load more derived links",()=>runPage(
        {op:"investigate",handle:current.handle,section:"recorded_derived",derived_after:derivedCont},
        (next)=>{
          for(const link of next.links??[]){current.extraLinks.push(link);appendInvLink(link);}
          derivedCont=next.scope?.derived_continuation??null;
          current.derivedContinuation=derivedCont;
        },
      ),{"data-testid":"investigate-load-more-derived"});
      b.disabled=inFlight;
      pager.append(b);
    }
    if(depCont){
      const b=button(inFlight?"Loading dependent links…":"Load more dependent links",()=>runPage(
        {op:"investigate",handle:current.handle,section:"registered_dependency_to_dependents",dependents_after:depCont},
        (next)=>{
          for(const link of next.links??[]){current.extraLinks.push(link);appendInvLink(link);}
          depCont=next.scope?.dependents_continuation??null;
          current.dependentsContinuation=depCont;
        },
      ),{"data-testid":"investigate-load-more-dependents"});
      b.disabled=inFlight;
      pager.append(b);
    }else if(!dependentsLoaded&&data.status==="partial"){
      const b=button(inFlight?"Loading registered dependents…":"Load registered dependents",()=>runPage(
        {op:"investigate",handle:current.handle,section:"registered_dependency_to_dependents"},
        (next)=>{
          dependentsLoaded=true;
          current.dependentsLoaded=true;
          for(const link of next.links??[]){current.extraLinks.push(link);appendInvLink(link);}
          depCont=next.scope?.dependents_continuation??null;
          current.dependentsContinuation=depCont;
        },
      ),{"data-testid":"investigate-load-dependents"});
      b.disabled=inFlight;
      pager.append(b);
    }
  };
  renderPager();
  links.append(reasonBox,pager,pagerFeedback);

  panel.append(revisions,links,el("pre",JSON.stringify(data.context,null,2),{class:"investigation-context"}));scope(panel,data);
  bind(data,()=>{if(current.data!==data)return;scrubDOM(current.workspace);current.workspace=null;current.extraLinks=[];current.derivedContinuation=null;current.dependentsContinuation=null;current.dependentsLoaded=false;current.investigationReason=null;if(view===current)queueMicrotask(()=>{if(view===current)render();});});
}

async function openActuationReceipts(options = {}, pushHistory = true) {
  const current = view, focus = document.activeElement, token = ++navigation;
  const receiptsScope = options.scope !== undefined ? options.scope : activeScope;
  const receiptsOutcome = options.outcome !== undefined ? options.outcome : null;
  const receiptsLimit = options.limit ?? 50;
  const after = options.after ?? null;
  const request = {
    op: "actuation_receipts",
    limit: receiptsLimit,
    ...(receiptsScope !== null && receiptsScope !== undefined ? { scope: receiptsScope } : {}),
    ...(receiptsOutcome ? { outcome: receiptsOutcome } : {}),
    ...(after ? { after } : {}),
  };
  let data;
  try {
    data = await api(request, true, () => token === navigation, {
      localFailureCodes: ["invalid_range", "reference_expired"],
    });
  } catch (error) {
    if (error.silent || token !== navigation) return;
    if (
      current &&
      current.kind === "actuation_receipts" &&
      ["invalid_range", "reference_expired"].includes(error.message)
    ) {
      current.feedback = `Operation did not complete (${error.message}${formatValidationSuffix(error)}).`;
      render();
      return;
    }
    throw error;
  }
  if (pushHistory && current && current.kind !== "actuation_receipts") remember(current, focus);
  view = {
    kind: "actuation_receipts",
    data,
    receiptsScope,
    receiptsOutcome,
    receiptsLimit,
    receiptsLimitDraft: String(receiptsLimit),
    after,
    feedback: null,
  };
  render();
}
function renderActuationReceipts() {
  const current = view, { panel } = shell();
  const data = current.data;
  panel.append(el("h2", "Actuation receipts"));
  panel.append(
    el(
      "p",
      "Read-only view of _fathomdb_actuation_receipts and source refs. Every receipt is evaluated against the active D01 disclosure policy; unpermitted, missing, or erasure-pending references are redacted fail-closed.",
      { class: "muted" },
    ),
  );
  const form = el("form", null, { class: "receipt-filters", "aria-label": "Actuation receipt filters" });
  let scopeSelect = null;
  if (isMultiScope() || current.receiptsScope !== null) {
    const scopeField = el("label", "Receipts scope");
    scopeSelect = buildScopeSelect("Receipts scope", current.receiptsScope ?? null, false);
    scopeField.append(scopeSelect);
    form.append(scopeField);
  }
  const outcomeField = el("label", "Outcome filter");
  const outcomeSelect = el("select", null, { "aria-label": "Outcome filter" });
  for (const [val, txt] of [
    ["", "All outcomes"],
    ["committed", "committed"],
    ["committed_closure_pending", "committed_closure_pending"],
    ["refused", "refused"],
    ["erased", "erased (requires --show-erased)"],
  ]) {
    outcomeSelect.append(el("option", txt, { value: val }));
  }
  outcomeSelect.value = current.receiptsOutcome ?? "";
  outcomeField.append(outcomeSelect);
  const [limitField, limitInput] = labelInput(
    "Receipts page size (1–200)",
    current.receiptsLimitDraft ?? String(current.receiptsLimit ?? 50),
  );
  limitInput.type = "number";
  limitInput.min = "1";
  limitInput.max = "200";
  limitInput.addEventListener("input", () => {
    current.receiptsLimitDraft = limitInput.value;
  });
  const actionsBar = el("div", null, { class: "actions" });
  actionsBar.append(
    el("button", "Apply receipt filters", { type: "submit", class: "primary" }),
    button(
      "Refresh receipts",
      () =>
        openActuationReceipts(
          {
            scope: current.receiptsScope,
            outcome: current.receiptsOutcome,
            limit: current.receiptsLimit,
            after: null,
          },
          false,
        ),
      { type: "button" },
    ),
  );
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    run(() => {
      const chosenScope = scopeSelect ? decodeScopeOption(scopeSelect.value) : current.receiptsScope;
      const chosenOutcome = outcomeSelect.value || null;
      const parsedLimit = parseBoundedInt(limitInput.value, 1, 200, 50, "Receipts page size");
      if (!parsedLimit.ok) {
        current.receiptsScope = chosenScope;
        current.receiptsOutcome = chosenOutcome;
        current.receiptsLimitDraft = limitInput.value;
        current.feedback = parsedLimit.message;
        render();
        return;
      }
      current.receiptsLimitDraft = String(parsedLimit.value);
      current.feedback = null;
      return openActuationReceipts(
        { scope: chosenScope, outcome: chosenOutcome, limit: parsedLimit.value, after: null },
        false,
      );
    });
  });
  form.append(outcomeField, limitField, actionsBar);
  panel.append(form);
  if (current.feedback) panel.append(el("p", current.feedback, { class: "action-error", role: "status" }));

  if (!data || data.evicted) {
    panel.append(
      el(
        "p",
        "Actuation receipts observation was evicted or expired. Refresh explicitly or apply filters to read again.",
        { class: "muted", role: "status", "data-testid": "receipts-evicted-notice" },
      ),
      button("Refresh receipts", () =>
        openActuationReceipts(
          {
            scope: current.receiptsScope,
            outcome: current.receiptsOutcome,
            limit: current.receiptsLimit,
            after: null,
          },
          false,
        ),
      ),
    );
    return;
  }

  const list = el("div", null, { class: "receipt-list", role: "list" });
  if (!data.items.length) {
    list.append(el("p", "No visible actuation receipts matched this filter."));
  }
  for (const receipt of data.items) {
    const card = el("article", null, {
      class: `receipt-card${receipt.redacted_by_policy ? " redacted" : ""}`,
      role: "listitem",
      "data-operation-id": receipt.operation_id,
    });
    const header = el("div", null, { class: "receipt-header" });
    header.append(
      el("h3", receipt.operation_id),
      el("span", formatReceiptOutcome(receipt.outcome), { class: "badge" }),
    );
    if (receipt.redacted_by_policy) {
      header.append(el("span", "redacted_by_policy", { class: "badge" }));
    }
    card.append(header);
    if (receipt.redacted_by_policy) {
      card.append(
        el(
          "p",
          "Redacted by active D01 disclosure policy (referenced artifact or source is withheld, missing, inactive, or erasure-pending).",
          { class: "muted" },
        ),
      );
    }
    metricsList(card, [
      ["Scope", receipt.scope === null ? "Redacted (unscoped policy guard)" : scopeLabel(receipt.scope)],
      ["Operations count", receipt.operations_count === null ? "null" : String(receipt.operations_count)],
      ["Resulting write boundary", receipt.resulting_write_boundary ?? "null"],
      ["Dependency generation", receipt.resulting_dependency_generation ?? "null"],
      ["Projection generation", receipt.projection_generation_id ?? "null"],
      ["Request SHA-256", receipt.request_sha256 ?? "null"],
      ["Reason codes", JSON.stringify(receipt.reason_codes ?? [])],
      ["Refused index / field", `${receipt.refused_operation_index ?? "null"} / ${receipt.refused_field_path ?? "null"}`],
      ["Closure operation IDs", JSON.stringify(receipt.closure_operation_ids ?? [])],
      ["Pending projection cursors", JSON.stringify(receipt.pending_projection_write_cursors ?? [])],
    ]);
    const targets = receipt.affected_targets ?? [];
    if (targets.length) {
      const targetBar = el("div", null, { class: "actions", "aria-label": `Affected targets for ${receipt.operation_id}` });
      for (const t of targets) {
        const labelName = t.record?.logical_id ?? t.revision_id ?? t.record?.write_cursor;
        targetBar.append(
          button(`Open affected target ${labelName}`, () => openDetail(t.handle), {
            "data-revision-id": t.revision_id,
          }),
        );
      }
      card.append(targetBar);
    }
    if ((receipt.source_refs ?? []).length) {
      const refDetails = el("details", null, { class: "exact-evidence" });
      refDetails.append(
        el(
          "summary",
          `Source refs (${receipt.source_refs.length}${receipt.source_refs_truncated ? ` of ${receipt.source_refs_total} — truncated at 256` : ""})`,
        ),
        el("pre", JSON.stringify(receipt.source_refs, null, 2)),
      );
      card.append(refDetails);
    }
    list.append(card);
  }
  panel.append(list);

  const pager = el("div", null, { class: "actions" });
  if (current.after) {
    pager.append(
      button("First receipts page", () =>
        openActuationReceipts(
          { scope: current.receiptsScope, outcome: current.receiptsOutcome, limit: current.receiptsLimit, after: null },
          false,
        ),
      ),
    );
  }
  if (data.scope?.continuation) {
    pager.append(
      button(
        "Next receipts page",
        () =>
          openActuationReceipts(
            {
              scope: current.receiptsScope,
              outcome: current.receiptsOutcome,
              limit: current.receiptsLimit,
              after: data.scope.continuation,
            },
            false,
          ),
        { "data-testid": "receipts-next-page" },
      ),
    );
  }
  if (pager.childElementCount) panel.append(pager);
  scope(panel, data);
  bind(data, () => {
    if (current.data !== data) return;
    current.data = null;
    if (view === current) queueMicrotask(() => { if (view === current) render(); });
  });
}

function collectComparisonHandles(item,content,metadataHandles) {
  const data=item.data;
  if(item.request.handle)content.add(item.request.handle);
  for(const handle of [data.scope?.origin?.handle,data.seed?.origin?.handle])if(handle)content.add(handle);
  for(const entry of entries(data,item.request))for(const origin of entry.origins)
    if(origin.handle)(origin.metadataOnly?metadataHandles:content).add(origin.handle);
}
function pinDescriptor(current,data) {
  const obsReq=observations.get(data.observation)?.request??current.request;
  return {kind:data.scope?.route==="actual_serving_graph_evidence"?"graph_evidence":current.kind,
    handle:current.handle??null,seedClass:current.seedClass??null,seedExpanded:current.seedExpanded??false,source:current.source?.observation??null,declarations:current.declarations?.observation??null,
    asOf:asOfFromRequest(obsReq),
    selected:current.selected??null,expanded:current.expansions?[...current.expansions]:null};
}
function pinControls(parent,current,data,prefix="") {
  if(!data?.observation||data.evicted)return;
  const controls=el("div",null,{class:"actions","aria-label":`${prefix}observation pins`});
  for(const side of ["A","B"])controls.append(button(`${pins[side].id?"Replace":"Pin"} ${prefix}${side}`,async()=>{
    const slot=pins[side],version=++slot.version,at=cacheVersion,nav=navigation;
    const accept=()=>view===current&&nav===navigation&&version===slot.version&&at===cacheVersion&&!data.evicted&&(current.data===data||current.native===data);
    if(!(await validate(current,accept))||!accept()||!observations.has(data.observation))return;
    const old=slot.id;
    slot.id=data.observation;slot.descriptor=pinDescriptor(current,data);delete slot.state;
    clearComparison();
    if(cacheBytes()>cacheCap){slot.id=null;slot.descriptor=null;slot.state="budget refused";slot.version++;say(`${side} pin refused: observation budget exhausted.`);}
    else say(`${side} pinned.`);
    releasePinOnly(old);render();
  },{"data-pin-side":side,"data-pin-prefix":prefix}));
  parent.append(controls);
}
function releasePinOnly(id) {
  if(!id||Object.values(pins).some(slot=>slot.id===id))return;
  const data=observations.get(id)?.data;
  if(data&&![view,...history].some(saved=>saved?.data===data||saved?.source===data||saved?.native===data||saved?.associations===data))releaseObservation(data);
}
function unpin(side) {
  const slot=pins[side],old=slot.id;
  slot.version++;slot.id=null;slot.descriptor=null;delete slot.state;
  clearComparison();releasePinOnly(old);render();
  say(`${side} unpinned.`);
  [...root.querySelectorAll("button")].find(b=>b.textContent==="Compare observations")?.focus();
}
function pinToken() {return [pins.A.version,pins.B.version,cacheVersion,navigation].join(":");}
async function comparisonAction(action) {
  const current=view,token=pinToken(),accept=()=>view===current&&token===pinToken();
  if(await validate(current,accept)&&accept())await action();
}
async function openComparison() {
  const previous=view,focus=document.activeElement,token=++navigation;
  const accept=()=>navigation===token&&view===previous;
  if(!(await validate(previous,accept))||!accept())return;
  remember(previous,focus);view={kind:"comparison",data:{},mode:"union",start:0};render();
}
function sideContext(item) {
  const data=item.data;
  return {request:data.request??item.request,submitted_request:item.request,seed:data.seed??null,status:data.status,
    grouping:data.query_context?.grouping??null,soft_fallback:data.query_context?.soft_fallback??null,
    scope:data.scope,admission:data.admission??null,metadata:data.metadata??null,original_query_context:data.query_context??null,later_policy_read_context:data.context,
    population:data.scope?.population??"unknown; inspect route-specific scope facts",
    meaning:"Separate actual observation. No shared snapshot or inferred omission cause."};
}
function renderComparison() {
  clearComparison();
  const current=view,{panel}=shell();current.workspace=panel;panel.classList.add("comparison-workspace");
  panel.append(el("h2","Compare observations"),el("p","A missing side means not returned in this bounded observation. It does not establish database absence, rank zero or an omission cause. Each method retains its own values; observations keep separate contexts."));
  const sides={};
  for(const side of ["A","B"]) {
    const slot=pins[side],item=observations.get(slot.id),section=el("section",null,{class:`comparison-side-${side}`,"aria-label":`Observation ${side}`});
    section.append(el("h3",`Observation ${side}`));
    if(item){sides[side]=item;section.append(button(`Open ${side} original observation`,()=>comparisonAction(()=>openPinned(side))),button(`Unpin ${side}`,()=>unpin(side)));}
    else section.append(el("p",slot.state?`Observation ${slot.state}; select and pin a fresh actual observation explicitly.`:"Observation not pinned."));
    panel.append(section);
  }
  // Charge transient adapters, key indexes, descriptor text, DOM and captured controls
  // before constructing them. Pinning has no additional observation/byte allowance.
  const owners=[...new Set(Object.values(sides))];
  comparisonBytes=65536+owners.reduce((n,item)=>n+item.bytes*4,0);
  if(cacheBytes()>cacheCap){comparisonBytes=0;panel.append(el("p","Comparison refused: shared observation byte budget exhausted. Unpin or release observations and try explicitly.",{role:"alert"}));return;}
  for(const side of Object.keys(sides)){const parent=panel.querySelector(`.comparison-side-${side}`);observationSummary(parent,sides[side].data,sides[side].request);exactEvidence(parent,"Exact original observation",el("pre",JSON.stringify(sideContext(sides[side]),null,2)));}
  const label=el("label","Comparison membership"),mode=el("select",null,{"aria-label":"Comparison membership"});
  for(const value of ["union","intersection"])mode.append(el("option",value,{value}));mode.value=current.mode;
  mode.addEventListener("change",()=>run(()=>comparisonAction(()=>{current.mode=mode.value;current.start=0;render();})));label.append(mode);panel.append(label);
  const left=entries(sides.A?.data,sides.A?.request),right=entries(sides.B?.data,sides.B?.request);
  const page=comparisonPage(left,right,{mode:current.mode,start:current.start});
  panel.append(el("p","Membership compares typed native result entries, not canonical origins. Distinct entries can refer to the same exact record revision.",{class:"membership-unit"}));
  const matches=canonicalCorrespondence(left,right),correspondences=el("section",null,{class:"canonical-correspondences","aria-label":"Verified canonical correspondences"});
  correspondences.append(el("h3","Verified canonical correspondences"),el("p",`${matches.size} shared exact canonical revisions; native entries, ranks and metrics remain separate.`));
  for(const group of matches.values()){
    const origin=group.A[0].origins[0],record=origin.record,name=record.logical_id??record.revision_id;
    correspondences.append(el("p",`${name} · ${record.class} cursor ${record.write_cursor} · revision ${record.revision_id} · A: ${group.A.length} native entries; B: ${group.B.length} native entries`),button(`Open shared exact origin ${name}`,()=>comparisonAction(()=>openDetail(origin.handle))));
  }
  panel.append(correspondences);
  panel.append(el("p",`${page.total} typed entries in bounded ${current.mode}; showing ${page.rows.length?current.start+1:0}–${current.start+page.rows.length}.`,{class:"comparison-count"}));
  for(const row of page.rows) {
    const article=el("article",null,{class:"comparison-row"});article.append(el("h3",(row.A??row.B).label),el("p",row.A&&row.B?"Returned in A and B":row.A?"Returned in A only":"Returned in B only"));
    for(const side of ["A","B"]) {
      const entry=row[side],section=el("section",null,{"aria-label":`${side} entry`});section.append(el("h4",side));
      if(!entry)section.append(el("p","This typed result entry was not returned in this bounded observation; inspect verified canonical correspondences separately."));
      else {
        section.append(el("pre",JSON.stringify(entry.identity,null,2),{class:"comparison-identity"}),el("p",entry.rank===null?"Rank: not applicable or unavailable":`Original rank: ${entry.rank}`),el("p",`${entry.metric} · ${entry.direction} · value: ${entry.value??"not applicable or unavailable"}`));
        if(entry.item.representative_branch)section.append(el("p",`Representative arm: ${entry.item.representative_branch}; does not describe every contributor.`));
        if(entry.item.payload)section.append(el("pre",entry.item.payload.text,{class:"comparison-payload"}),el("p",`Original payload scope ${entry.item.payload.scope??"unknown"}; complete ${entry.item.payload.complete??"unknown"}; bytes ${entry.item.payload.total_bytes??"unknown"}`));
        section.append(el("p",`${entry.origins.length} recorded exact origin choices; origin correlation does not merge result entries.`));
        for(const origin of entry.origins.slice(0,5))if(origin.handle) {
          const name=origin.record.logical_id??origin.record.revision_id??origin.record.write_cursor;
          const open=button(`Open ${side} origin ${name}`,()=>comparisonAction(()=>openDetail(origin.handle)));
          open.disabled=!!origin.metadataOnly;section.append(open);
          if(origin.metadataOnly)section.append(el("p","Payload withheld; this observation contains metadata only."));
        }
        if(entry.origins.length>5)section.append(el("p","Additional exact origin choices are available in the original observation."));
      }
      article.append(section);
    }
    panel.append(article);
  }
  const controls=el("div",null,{class:"actions"});
  if(current.start)controls.append(button("Previous comparison page",()=>comparisonAction(()=>{current.start=Math.max(0,current.start-50);render();})));
  if(current.start+page.rows.length<page.total)controls.append(button("Next comparison page",()=>comparisonAction(()=>{current.start+=50;render();})));
  panel.append(controls);
}
async function openPinned(side) {
  const slot=pins[side],item=observations.get(slot.id);if(!item)return;
  const descriptor=slot.descriptor,request=item.request,previous=view,focus=document.activeElement;
  navigation++;remember(previous,focus);
  const restoredRequest=structuredClone(item.data.request??request);
  delete restoredRequest.cursor;
  const srvCollapse=restoredRequest.collapse??request.collapse;
  const srvFilter=restoredRequest.filter??request.filter;
  const srvView=restoredRequest.view??request.view;
  const srvGraph=restoredRequest.graph_options??request.graph_options;
  const srvScope=restoredRequest.scope!==undefined?restoredRequest.scope:(request.scope!==undefined?request.scope:null);
  view={...descriptor,data:item.data,source:observations.get(descriptor.source)?.data??{evicted:true},declarations:observations.get(descriptor.declarations)?.data??null,
    request:restoredRequest,asOfDraft:descriptor.asOf?structuredClone(descriptor.asOf):asOfFromRequest(request),
    edgePredicatesDraft:Array.isArray(restoredRequest.edge_predicates)&&restoredRequest.edge_predicates.length?JSON.stringify(restoredRequest.edge_predicates):"",
    targetPredicatesDraft:Array.isArray(restoredRequest.target_predicates)&&restoredRequest.target_predicates.length?JSON.stringify(restoredRequest.target_predicates):"",
    resultLimitDraft:String(restoredRequest.result_limit??50),
    propertyPredicatesDraft:Array.isArray(restoredRequest.filter?.property_predicates)&&restoredRequest.filter.property_predicates.length?JSON.stringify(restoredRequest.filter.property_predicates):"",
    lexicalMaxPerGroupDraft:String(srvCollapse?.max_per_group??1),
    servingPredicatesDraft:Array.isArray(restoredRequest.filter?.property_predicates)&&restoredRequest.filter.property_predicates.length?JSON.stringify(restoredRequest.filter.property_predicates):(Array.isArray(request.property_predicates)&&request.property_predicates.length?JSON.stringify(request.property_predicates):""),
    servingUseGraphArm:!!(restoredRequest.use_graph_arm??request.use_graph_arm),
    servingScope:srvScope,
    servingCollapseByDraft:srvCollapse?.collapse_by??"",
    servingMaxPerGroupDraft:String(srvCollapse?.max_per_group??1),
    servingFilter:{
      kind:srvFilter?.kind??"",
      source_type:srvFilter?.source_type??"",
      status:srvFilter?.status??"",
      created_after:srvFilter?.created_after!=null?String(srvFilter.created_after):"",
      attr_name:srvFilter?.attributes?.[0]?.[0]??"",
      attr_value:srvFilter?.attributes?.[0]?.[1]??"",
    },
    servingView:{
      include_superseded:!!srvView?.include_superseded,
      include_inactive:!!srvView?.include_inactive,
      include_out_of_window:!!srvView?.include_out_of_window,
      valid_as_of:srvView?.valid_as_of!=null?String(srvView.valid_as_of):"",
    },
    servingGraphSeed:srvGraph?.graph_seed??"graph_fts",
    servingGraphSeedK:String(srvGraph?.graph_seed_k??10),
    servingGraphEdgeKinds:Array.isArray(srvGraph?.graph_edge_kinds)?srvGraph.graph_edge_kinds.join(", "):"",
    servingGraphEdgePredicatesDraft:Array.isArray(srvGraph?.graph_edge_predicates)&&srvGraph.graph_edge_predicates.length?JSON.stringify(srvGraph.graph_edge_predicates):"",
    servingIncludeSnippets:!!(restoredRequest.include_snippets??request.include_snippets),
    servingIncludeHints:!!(restoredRequest.include_hints??request.include_hints),
    servingFeedback:null,
    graphFeedback:null,
    className:request.class,filter:request.filter,after:request.after,sample:request.op==="sample",
    lastRequest:request.op==="serving"||request.op==="neighborhood"?request:null,
    nativeQuery:request.query??"",expansions:new Map(descriptor.expanded??[]),native:null};
  if(!["lexical","vector"].includes(view.kind))delete view.source;
  render();
}
function renderFrozenGraph() {
  const current=view,{panel}=shell(),data=current.data;current.workspace=panel;
  panel.append(el("h2","Actual frozen graph evidence"),el("pre",JSON.stringify(sideContext(observations.get(data.observation)),null,2),{class:"native-graph-context"}));
  for(const entry of entries(data,{op:"graph_serving"})) {
    const section=el("section");section.append(el("h3",entry.label),el("pre",entry.item.payload.text),el("pre",JSON.stringify(entry.item.evidence,null,2)));
    renderGraphProperties(section,"Target properties",entry.item.payload.properties,entry.item.target);
    renderGraphProperties(section,"Terminal edge properties",entry.item.payload.terminal_edge_properties,entry.item.terminal_edge);
    for(const origin of entry.origins)if(origin.handle)section.append(button(`Open native origin ${origin.record.revision_id??origin.record.write_cursor}`,()=>openDetail(origin.handle)));
    panel.append(section);
  }
  pinControls(panel,current,data,"native graph ");
  bind(data,()=>{scrubDOM(current.workspace);current.workspace=null;});
}

function renderPcaScatterSvg(parent, projection) {
  const wrap = el("section", null, {
    class: "pca-wrap",
    "aria-label": "2D PCA projection",
    "data-testid": "vector-pca-section",
  });
  wrap.append(el("h4", "2D PCA vector projection (zero-CDN inline SVG)"));
  wrap.append(
    el(
      "p",
      projection?.warning ?? "2D linear projection — not exact distance, not stored edges",
      { class: "pca-warning", role: "note", "data-testid": "vector-pca-warning" },
    ),
  );
  if (!projection || !projection.available || !Array.isArray(projection.points) || !projection.points.length) {
    wrap.append(
      el(
        "p",
        `2D projection unavailable (${projection?.reason ?? "not requested"}).`,
        { class: "muted", "data-testid": "vector-pca-unavailable" },
      ),
    );
    parent.append(wrap);
    return;
  }
  const ev = Array.isArray(projection.explained_variance_ratio)
    ? projection.explained_variance_ratio.map((v) =>
        Number.isFinite(Number(v)) ? `${(Number(v) * 100).toFixed(1)}%` : "n/a",
      )
    : ["n/a", "n/a"];
  wrap.append(
    el(
      "p",
      `${projection.point_count} points (cap ${projection.point_cap}) · method ${projection.method} · explained variance: PC1 ${ev[0]}, PC2 ${ev[1]}`,
      { class: "muted", "data-testid": "vector-pca-meta" },
    ),
  );

  const finitePoints = projection.points.filter(
    (pt) =>
      typeof pt.x === "number" &&
      Number.isFinite(pt.x) &&
      typeof pt.y === "number" &&
      Number.isFinite(pt.y),
  );
  if (!finitePoints.length) {
    wrap.append(el("p", "No finite coordinates to render.", { class: "muted" }));
    parent.append(wrap);
    return;
  }

  let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity;
  for (const pt of finitePoints) {
    const x = Number(pt.x), y = Number(pt.y);
    if (x < minX) minX = x;
    if (x > maxX) maxX = x;
    if (y < minY) minY = y;
    if (y > maxY) maxY = y;
  }
  const spanX = maxX - minX;
  const spanY = maxY - minY;
  const mapX = (x) => {
    const raw = spanX > 1e-12 ? 40 + ((x - minX) / spanX) * 400 : 240;
    return Math.max(40, Math.min(440, raw));
  };
  const mapY = (y) => {
    const raw = spanY > 1e-12 ? 250 - ((y - minY) / spanY) * 220 : 140;
    return Math.max(30, Math.min(250, raw));
  };

  const SVG_NS = "http://www.w3.org/2000/svg";
  const svgEl = (tag, attrs = {}) => {
    const node = document.createElementNS(SVG_NS, tag);
    for (const [k, v] of Object.entries(attrs)) node.setAttribute(k, String(v));
    return node;
  };

  const svg = svgEl("svg", {
    viewBox: "0 0 480 280",
    class: "pca-svg",
    role: "img",
    "aria-label": "2D PCA scatter projection of seed and compared vectors",
    "data-testid": "vector-pca-svg",
  });
  // Axes
  svg.append(
    svgEl("line", { x1: 30, y1: 140, x2: 450, y2: 140, class: "pca-axis" }),
    svgEl("line", { x1: 240, y1: 20, x2: 240, y2: 260, class: "pca-axis" }),
  );
  const roleClass = (role) => {
    if (role === "seed") return "pca-point pca-point-seed";
    if (role === "both") return "pca-point pca-point-both";
    if (role === "exact_only") return "pca-point pca-point-exact";
    return "pca-point pca-point-shortlist";
  };

  for (const pt of finitePoints) {
    const cx = mapX(Number(pt.x)).toFixed(2);
    const cy = mapY(Number(pt.y)).toFixed(2);
    const label = pt.record?.logical_id ?? `vector row ${pt.vector_rowid}`;
    const circle = svgEl("circle", {
      cx,
      cy,
      r: pt.role === "seed" ? "7" : "5",
      class: roleClass(pt.role),
      tabindex: "0",
      role: "button",
      "aria-label": `Inspect ${label} (${pt.role}, exact L2 ${Number(pt.exact_l2_distance ?? 0).toFixed(4)}, hamming ${pt.hamming_distance ?? 0})`,
      "data-vector-rowid": pt.vector_rowid,
    });
    const title = svgEl("title");
    title.textContent = `${label} (${pt.role}) · PC1 ${Number(pt.x).toFixed(3)}, PC2 ${Number(pt.y).toFixed(3)}`;
    circle.append(title);
    if (pt.handle) {
      const open = () => run(() => openDetail(pt.handle));
      circle.addEventListener("click", open);
      circle.addEventListener("keydown", (ev) => {
        if (ev.key === "Enter" || ev.key === " ") {
          ev.preventDefault();
          open();
        }
      });
    }
    svg.append(circle);
  }
  wrap.append(svg);
  const legend = el("div", null, { class: "pca-legend" });
  legend.append(
    el("span", "Red: seed"),
    el("span", "Blue: both shortlist & exact top"),
    el("span", "Green: exact top only"),
    el("span", "Amber: binary shortlist only"),
  );
  wrap.append(legend);
  parent.append(wrap);
}

function renderVectorStageCompare(panel, data, execute) {
  const results = el("section", null, {
    class: "stage-compare-results",
    "aria-label": "Vector stage comparison",
    "data-testid": "vector-stage-compare-results",
  });
  results.append(el("h3", "Binary shortlist vs. exact float L2 comparison"));
  const sc = data.scope ?? {};
  results.append(
    el(
      "p",
      `Profile ${sc.profile ?? "unknown"} · quant_mode ${sc.quant_mode ?? "unknown"} · binary ${sc.binary_encoding ?? "unknown"} · SQ8 ${sc.sq8_present ? sc.sq8_encoding : "not present"} · compatible kinds: ${(sc.compatible_kinds ?? []).join(", ") || "none"}`,
      { class: "muted", "data-testid": "vector-stage-meta" },
    ),
    el("p", formatStageOverlap(data.overlap), { "data-testid": "vector-stage-overlap" }),
  );
  const toggleBtn = button(
    data.request?.include_projection ? "Hide 2D PCA projection" : "Compute 2D PCA projection",
    () =>
      execute({
        op: "vector_stage_compare",
        handle: data.request.handle,
        vector_rowid: data.request.vector_rowid,
        limit: data.request.limit ?? 10,
        shortlist_k: data.request.shortlist_k ?? 50,
        include_projection: !data.request?.include_projection,
      }),
  );
  results.append(toggleBtn);
  if (data.projection) {
    renderPcaScatterSvg(results, data.projection);
  }

  const grid = el("div", null, { class: "stage-compare-grid" });
  const binCol = el("section", null, {
    class: "stage-card",
    "aria-label": "Binary Hamming shortlist",
    "data-testid": "stage-binary-shortlist",
  });
  binCol.append(el("h4", `Stage 1: Binary Hamming shortlist (${(data.binary_shortlist ?? []).length})`));
  for (const item of data.binary_shortlist ?? []) {
    const card = el("article", null, { class: "vector-hit" });
    const name = item.origin?.targets?.[0]?.record?.logical_id ?? `vector row ${item.vector_rowid}`;
    const sq8Text =
      item.sq8_l2_distance !== null && item.sq8_l2_distance !== undefined
        ? ` · SQ8 L2 ${Number(item.sq8_l2_distance).toFixed(4)}`
        : "";
    card.append(
      el("h5", `#${item.binary_rank} ${name}`),
      el(
        "p",
        `Hamming ${item.hamming_distance}${sq8Text} · Exact L2 ${Number(item.exact_l2_distance).toFixed(4)} · Exact rank ${item.exact_rank ?? "outside top-K"}`,
      ),
    );
    vectorOrigins(card, item);
    binCol.append(card);
  }
  const exCol = el("section", null, {
    class: "stage-card",
    "aria-label": "Exact float32 L2 neighbors",
    "data-testid": "stage-exact-neighbors",
  });
  exCol.append(el("h4", `Stage 3: Exact float32 L2 (${(data.exact_neighbors ?? []).length})`));
  for (const item of data.exact_neighbors ?? []) {
    const card = el("article", null, { class: "vector-hit" });
    const name = item.origin?.targets?.[0]?.record?.logical_id ?? `vector row ${item.vector_rowid}`;
    const sq8Text =
      item.sq8_l2_distance !== null && item.sq8_l2_distance !== undefined
        ? ` · SQ8 L2 ${Number(item.sq8_l2_distance).toFixed(4)}`
        : "";
    card.append(
      el("h5", `#${item.exact_rank} ${name}`),
      el(
        "p",
        `Exact L2 ${Number(item.exact_l2_distance).toFixed(4)}${sq8Text} · Hamming ${item.hamming_distance} · Binary rank ${item.binary_rank ?? "outside shortlist"}`,
      ),
    );
    vectorOrigins(card, item);
    exCol.append(card);
  }
  grid.append(binCol, exCol);
  results.append(grid);
  exactEvidence(
    results,
    "Raw stage comparison JSON",
    el("pre", JSON.stringify({ request: data.request, seed: data.seed, overlap: data.overlap, scope: data.scope, context: data.context }, null, 2), {
      class: "vector-context raw-evidence",
    }),
  );
  panel.append(results);
}

const DPI_CHECK_NAMES = [
  "dependency_chain",
  "active_searchable_orphans",
  "projection_generation",
  "mutation_readiness",
  "edge_endpoint_integrity",
];

async function openHealth(pushHistory = true) {
  const current = view, focus = document.activeElement;
  const next = {
    kind: "health",
    healthScope: activeScope,
    fullCheck: false,
    data: null,
    dpiData: null,
    dpiChecks: [...DPI_CHECK_NAMES],
    dpiWorkDraft: "2000",
    dpiFindingsDraft: "50",
    feedback: null,
    dpiFeedback: null,
  };
  if (pushHistory) remember(current, focus);
  view = next;
  await runIntegrityCheck(next);
}

async function runIntegrityCheck(target, accept = null) {
  const token = ++navigation;
  const ok = accept ?? (() => token === navigation && view === target);
  const req = {
    op: "integrity_check",
    full: Boolean(target.fullCheck),
    ...(target.healthScope !== null && target.healthScope !== undefined && target.healthScope !== ""
      ? { scope: target.healthScope }
      : {}),
  };
  try {
    const data = await api(req, true, ok, { preserveViewOnFailure: true });
    if (!ok()) return;
    target.data = data;
    target.feedback = null;
    render();
  } catch (error) {
    if (error.silent || !ok()) return;
    target.feedback =
      error.message === "budget_exhausted"
        ? "Integrity scan reached the read-only progress or time budget and stopped safely."
        : `Integrity check did not complete (${error.message}).`;
    render();
  }
}

async function runDataPlaneIntegrity(target, cursor = null) {
  const token = ++navigation;
  const ok = () => token === navigation && view === target;
  const workParsed = parseBoundedInt(target.dpiWorkDraft, 1, 10000, 2000, "Max work units");
  if (!workParsed.ok) {
    target.dpiFeedback = workParsed.message;
    render();
    return;
  }
  const findingsParsed = parseBoundedInt(target.dpiFindingsDraft, 1, 100, 50, "Max findings");
  if (!findingsParsed.ok) {
    target.dpiFeedback = findingsParsed.message;
    render();
    return;
  }
  const checks = Array.isArray(target.dpiChecks) && target.dpiChecks.length ? target.dpiChecks : [...DPI_CHECK_NAMES];
  const req = {
    op: "data_plane_integrity",
    checks,
    max_work_units: workParsed.value,
    max_findings: findingsParsed.value,
    ...(cursor ? { cursor } : {}),
    ...(target.healthScope !== null && target.healthScope !== undefined && target.healthScope !== ""
      ? { scope: target.healthScope }
      : {}),
  };
  try {
    const data = await api(req, true, ok, { preserveViewOnFailure: true });
    if (!ok()) return;
    target.dpiData = data;
    target.dpiFeedback = null;
    render();
  } catch (error) {
    if (error.silent || !ok()) return;
    if (error.message === "budget_exhausted") {
      target.dpiFeedback =
        "Findings limit exceeded in one bounded step — raise max_findings up to 100, narrow checks, or run `fathomdb doctor data-plane-integrity --unbounded`.";
    } else if (error.message === "reference_expired") {
      if (target.dpiData) target.dpiData.next_cursor = null;
      target.dpiFeedback =
        "Snapshot drifted or cursor expired — start a fresh data-plane integrity check.";
    } else {
      target.dpiFeedback = `Data-plane integrity check did not complete (${error.message}).`;
    }
    render();
  }
}

function renderHealth() {
  const current = view, { panel } = shell();
  current.workspace = panel;
  panel.append(
    el("h2", "Health & anomalies"),
    el(
      "p",
      "Strictly read-only structural and bounded data-plane integrity inspection under active disclosure policy. Inspector performs zero writes or repairs.",
      { class: "muted" },
    ),
  );

  if (isMultiScope() || current.healthScope !== null) {
    const scopeForm = el("div", null, { class: "scope-switcher" });
    const scopeLabelEl = el("label", "Health scope");
    const scopeSelect = buildScopeSelect("Health scope", current.healthScope, false);
    scopeSelect.addEventListener("change", () => {
      current.healthScope = decodeScopeOption(scopeSelect.value);
      activeScope = current.healthScope;
      current.dpiData = null;
      current.dpiFeedback = null;
      run(() => runIntegrityCheck(current));
    });
    scopeLabelEl.append(scopeSelect);
    scopeForm.append(scopeLabelEl);
    panel.append(scopeForm);
  }

  // Section 1: integrity_check
  const icSection = el("section", null, {
    "aria-label": "Structural integrity check",
    "data-testid": "health-integrity-section",
  });
  icSection.append(el("h3", "Structural & semantic integrity (check_integrity)"));
  const icForm = el("form", null, { class: "filters" });
  const fullRow = el("label", null, { class: "checkbox-row" });
  const fullCb = el("input", null, { type: "checkbox", "aria-label": "Full integrity check" });
  fullCb.checked = Boolean(current.fullCheck);
  fullCb.addEventListener("change", () => {
    current.fullCheck = fullCb.checked;
  });
  fullRow.append(fullCb, el("span", "Full check (PRAGMA integrity_check + provenance + vector chunks)"));
  icForm.append(fullRow, el("button", "Run integrity check", { type: "submit" }));
  icForm.addEventListener("submit", (ev) => {
    ev.preventDefault();
    run(() => runIntegrityCheck(current));
  });
  icSection.append(icForm);
  if (current.feedback) {
    icSection.append(el("p", current.feedback, { role: "status", class: "warning" }));
  }
  const icData = current.data;
  if (icData) {
    if (icData.available === false) {
      icSection.append(
        el(
          "p",
          `Whole-database integrity check redacted when scoped (${icData.reason ?? "whole_database_check_redacted_when_scoped"}). Switch Health scope to All visible scopes to run.`,
          { class: "warning", role: "status", "data-testid": "health-scoped-redacted" },
        ),
      );
    } else {
      if (icData.scope?.advisory_note) {
        icSection.append(el("p", icData.scope.advisory_note, { class: "muted", role: "note" }));
      }
      const grid = el("div", null, { class: "health-grid" });
      for (const secKey of ["physical", "logical", "semantic"]) {
        const sec = icData[secKey];
        const card = el("article", null, {
          class: "health-card",
          "data-testid": `integrity-section-${secKey}`,
        });
        card.append(
          el("h4", `${secKey[0].toUpperCase() + secKey.slice(1)} section`),
          el("p", formatIntegritySectionStatus(sec), { class: "badge" }),
        );
        for (const f of sec?.findings ?? []) {
          const item = el("div", null, { class: "finding-row" });
          item.append(
            el(
              "p",
              `${f.code} (${f.stage})${f.redacted_by_policy ? " · redacted by policy" : ""}`,
              { class: "badge" },
            ),
            el("p", f.detail ?? ""),
          );
          card.append(item);
        }
        grid.append(card);
      }
      icSection.append(grid);
    }
  }
  panel.append(icSection);

  // Section 2: data_plane_integrity
  const dpiSection = el("section", null, {
    "aria-label": "Bounded data-plane integrity",
    "data-testid": "health-dpi-section",
  });
  dpiSection.append(el("h3", "Bounded data-plane integrity (resumable)"));
  const dpiForm = el("form", null, { class: "filters" });
  for (const name of DPI_CHECK_NAMES) {
    const row = el("label", null, { class: "checkbox-row" });
    const cb = el("input", null, { type: "checkbox", "aria-label": `Check ${name}` });
    cb.checked = current.dpiChecks.includes(name);
    cb.addEventListener("change", () => {
      if (cb.checked && !current.dpiChecks.includes(name)) current.dpiChecks.push(name);
      else if (!cb.checked) current.dpiChecks = current.dpiChecks.filter((c) => c !== name);
    });
    row.append(cb, el("span", name));
    dpiForm.append(row);
  }
  const [workLbl, workInput] = labelInput("Max work units (1–10000)", current.dpiWorkDraft);
  workInput.type = "number";
  workInput.min = "1";
  workInput.max = "10000";
  workInput.addEventListener("input", () => {
    current.dpiWorkDraft = workInput.value;
  });
  const [findLbl, findInput] = labelInput("Max findings (1–100)", current.dpiFindingsDraft);
  findInput.type = "number";
  findInput.min = "1";
  findInput.max = "100";
  findInput.addEventListener("input", () => {
    current.dpiFindingsDraft = findInput.value;
  });
  dpiForm.append(workLbl, findLbl, el("button", "Run data-plane check", { type: "submit" }));
  dpiForm.addEventListener("submit", (ev) => {
    ev.preventDefault();
    run(() => runDataPlaneIntegrity(current, null));
  });
  dpiSection.append(dpiForm);
  if (current.dpiFeedback) {
    dpiSection.append(
      el("p", current.dpiFeedback, { role: "status", class: "warning", "data-testid": "dpi-feedback" }),
    );
  }
  const dpiData = current.dpiData;
  if (dpiData) {
    if (dpiData.available === false) {
      dpiSection.append(
        el(
          "p",
          `Whole-database data-plane integrity redacted when scoped (${dpiData.reason ?? "whole_database_check_redacted_when_scoped"}).`,
          { class: "warning", role: "status", "data-testid": "dpi-scoped-redacted" },
        ),
      );
    } else {
      dpiSection.append(
        el(
          "p",
          `Status: ${dpiData.complete ? "complete" : "partial"} · checked ${dpiData.checked_count} units · ${(dpiData.findings ?? []).length} findings (${dpiData.redacted_count ?? 0} redacted)`,
          { "data-testid": "dpi-summary" },
        ),
      );
      if (!dpiData.complete && dpiData.next_cursor) {
        dpiSection.append(
          button("Resume next bounded step", () =>
            runDataPlaneIntegrity(current, dpiData.next_cursor),
          ),
        );
      } else if (!dpiData.complete && !dpiData.next_cursor) {
        dpiSection.append(
          el(
            "p",
            "Bounded scan stopped before completion without a resume cursor — narrow checks or restart.",
            { class: "warning", role: "status", "data-testid": "dpi-no-cursor-note" },
          ),
        );
      }
      if (Array.isArray(dpiData.check_counts) && dpiData.check_counts.length) {
        const list = el("ul");
        for (const cc of dpiData.check_counts) {
          list.append(
            el("li", `${cc.check}: checked ${cc.checked_count}, findings ${cc.finding_count}`),
          );
        }
        dpiSection.append(list);
      }
      for (const f of dpiData.findings ?? []) {
        const card = el("article", null, { class: "health-card", "data-testid": "dpi-finding" });
        card.append(
          el(
            "h4",
            `${f.code} · ${f.severity}${f.redacted_by_policy ? " · redacted by policy" : ""}`,
          ),
        );
        if (f.write_cursor) card.append(el("p", `write_cursor: ${f.write_cursor}`));
        if (f.dependency_id) card.append(el("p", `dependency_id: ${f.dependency_id}`));
        if (f.operation_id) card.append(el("p", `operation_id: ${f.operation_id}`));
        for (const target of f.targets ?? []) {
          const name = target.record?.logical_id ?? target.record?.revision_id ?? target.record?.write_cursor;
          card.append(button(`Inspect target ${name}`, () => openDetail(target.handle)));
        }
        dpiSection.append(card);
      }
      exactEvidence(
        dpiSection,
        "Raw data-plane integrity JSON",
        el("pre", JSON.stringify(dpiData, null, 2), { class: "raw-evidence" }),
      );
    }
  }
  panel.append(dpiSection);
  if (icData) {
    scope(panel, icData);
    bind(icData, () => {
      if (current.data !== icData) return;
      scrubDOM(current.workspace);
      current.workspace = null;
      if (view === current) queueMicrotask(() => { if (view === current) render(); });
    });
  }
  if (dpiData) {
    bind(dpiData, () => {
      if (current.dpiData !== dpiData) return;
      scrubDOM(current.workspace);
      current.workspace = null;
      if (view === current) queueMicrotask(() => { if (view === current) render(); });
    });
  }
}

async function openDistributions(pushHistory = true) {
  const current = view, focus = document.activeElement;
  const next = {
    kind: "distributions",
    distClass: "node",
    distScope: activeScope,
    distKind: "",
    distPropKey: "",
    distMaxRows: "10000",
    data: null,
    feedback: null,
  };
  if (pushHistory) remember(current, focus);
  view = next;
  await runDistributions(next);
}

async function runDistributions(target, accept = null) {
  const token = ++navigation;
  const ok = accept ?? (() => token === navigation && view === target);
  const maxParsed = parseBoundedInt(target.distMaxRows, 1, 100000, 10000, "Max rows");
  if (!maxParsed.ok) {
    target.feedback = maxParsed.message;
    render();
    return;
  }
  const req = {
    op: "distributions",
    class: target.distClass ?? "node",
    max_rows: maxParsed.value,
    ...(target.distScope !== null && target.distScope !== undefined ? { scope: target.distScope } : {}),
    ...(target.distKind?.trim() ? { kind: target.distKind.trim() } : {}),
    ...(target.distPropKey?.trim() ? { property_key: target.distPropKey.trim() } : {}),
  };
  try {
    const data = await api(req, true, ok, { preserveViewOnFailure: true });
    if (!ok()) return;
    target.data = data;
    target.feedback = null;
    render();
  } catch (error) {
    if (error.silent || !ok()) return;
    target.feedback = `Distributions query did not complete (${error.message}).`;
    render();
  }
}

function renderDistributions() {
  const current = view, { panel } = shell();
  current.workspace = panel;
  panel.append(
    el("h2", "Data summaries & property distributions"),
    el(
      "p",
      "Bounded policy-filtered facets and projected Filterable property distributions (canonical_property_values only).",
      { class: "muted" },
    ),
  );
  const form = el("form", null, { class: "filters" });
  const clsLbl = el("label", "Distribution class");
  const clsSel = el("select", null, { "aria-label": "Distribution class" });
  for (const [v, t] of [["node", "Canonical nodes"], ["edge", "Canonical edges"]]) {
    clsSel.append(el("option", t, { value: v }));
  }
  clsSel.value = current.distClass;
  clsSel.addEventListener("change", () => {
    current.distClass = clsSel.value;
  });
  clsLbl.append(clsSel);
  form.append(clsLbl);

  if (isMultiScope() || current.distScope !== null) {
    const scLbl = el("label", "Distribution scope");
    const scSel = buildScopeSelect("Distribution scope", current.distScope, false);
    scSel.addEventListener("change", () => {
      current.distScope = decodeScopeOption(scSel.value);
      activeScope = current.distScope;
    });
    scLbl.append(scSel);
    form.append(scLbl);
  }
  const [kLbl, kInp] = labelInput("Kind filter", current.distKind);
  kInp.addEventListener("input", () => {
    current.distKind = kInp.value;
  });
  const [pLbl, pInp] = labelInput("Property key filter", current.distPropKey);
  pInp.addEventListener("input", () => {
    current.distPropKey = pInp.value;
  });
  const [mLbl, mInp] = labelInput("Max rows (1–100000)", current.distMaxRows);
  mInp.type = "number";
  mInp.min = "1";
  mInp.max = "100000";
  mInp.addEventListener("input", () => {
    current.distMaxRows = mInp.value;
  });
  form.append(kLbl, pLbl, mLbl, el("button", "Compute distributions", { type: "submit" }));
  form.addEventListener("submit", (ev) => {
    ev.preventDefault();
    run(() => runDistributions(current));
  });
  panel.append(form);
  if (current.feedback) {
    panel.append(el("p", current.feedback, { role: "status", class: "warning" }));
  }

  const data = current.data;
  if (data) {
    const sc = data.scope ?? {};
    panel.append(
      el(
        "p",
        `Coverage: ${sc.coverage ?? "unknown"} (${data.status}) · examined ${sc.examined_rows ?? 0} · visible ${sc.visible_rows ?? 0} · withheld ${sc.withheld_rows ?? 0} · property source: ${sc.property_source ?? "unknown"}`,
        { "data-testid": "distributions-summary" },
      ),
    );
    const bodyCard = el("section", null, { class: "dist-card", "data-testid": "dist-body-bytes" });
    bodyCard.append(el("h3", "Body bytes summary"), el("p", formatBodyBytesSummary(data.body_bytes_summary)));
    panel.append(bodyCard);

    const facetGrid = el("div", null, { class: "dist-grid", "data-testid": "dist-facets" });
    const renderFacetCard = (title, facet) => {
      if (!facet) return;
      const card = el("article", null, { class: "dist-card" });
      card.append(el("h4", title));
      const list = el("ul");
      for (const b of facet.buckets ?? []) list.append(el("li", `${b.key === "" ? '""' : b.key}: ${b.count}`));
      if (facet.other_count) list.append(el("li", `other: ${facet.other_count}`));
      card.append(list);
      facetGrid.append(card);
    };
    renderFacetCard("By kind", data.facets?.by_kind);
    renderFacetCard("By scope", data.facets?.by_scope);
    renderFacetCard("By state", data.facets?.by_state);
    renderFacetCard("By structural role", data.facets?.by_role);
    if (data.facets?.by_lifecycle) {
      const lc = data.facets.by_lifecycle;
      const card = el("article", null, { class: "dist-card" });
      card.append(
        el("h4", "By lifecycle"),
        el("p", `current_active: ${lc.current_active} · superseded: ${lc.superseded} · inactive_other: ${lc.inactive_other}`),
      );
      facetGrid.append(card);
    }
    panel.append(facetGrid);

    panel.append(el("h3", "Projected Filterable property distributions"));
    if (!data.properties?.length) {
      panel.append(el("p", "No projected Filterable property values observed in this bounded scan.", { class: "muted" }));
    } else {
      const propGrid = el("div", null, { class: "dist-grid", "data-testid": "dist-properties" });
      for (const prop of data.properties) {
        const card = el("article", null, { class: "dist-card", "data-testid": `dist-prop-${prop.key}` });
        const cov =
          prop.coverage_ratio !== null && prop.coverage_ratio !== undefined
            ? `${(Number(prop.coverage_ratio) * 100).toFixed(1)}%`
            : "unavailable (partial)";
        const miss =
          prop.missing_count !== null && prop.missing_count !== undefined
            ? String(prop.missing_count)
            : "unavailable (partial)";
        card.append(
          el("h4", prop.key),
          el("p", `Present ${prop.present_count} · Missing ${miss} · Coverage ${cov}`),
          el(
            "p",
            `Types: string ${prop.type_counts?.string ?? 0}, int ${prop.type_counts?.integer ?? 0}, float ${prop.type_counts?.float ?? 0}, bool ${prop.type_counts?.boolean ?? 0}`,
            { class: "muted" },
          ),
        );
        if (prop.numeric) {
          const n = prop.numeric;
          card.append(
            el(
              "p",
              `Numeric (${n.count}): min ${n.min_i64 ?? n.min} · p50 ${n.p50} · max ${n.max_i64 ?? n.max}${n.precision_lossy ? " (i64 > 2^53 precision lossy in f64)" : ""}`,
            ),
          );
        }
        if (prop.boolean) {
          card.append(el("p", `Boolean: true ${prop.boolean.true_count} · false ${prop.boolean.false_count}`));
        }
        if (prop.top_strings?.length) {
          const ul = el("ul");
          for (const s of prop.top_strings) {
            ul.append(el("li", `${s.value}${s.truncated ? "…" : ""}: ${s.count}`));
          }
          card.append(el("p", `Top strings (${prop.top_strings_mode}):`, { class: "muted" }), ul);
        }
        propGrid.append(card);
      }
      panel.append(propGrid);
    }
    scope(panel, data);
    bind(data, () => {
      if (current.data !== data) return;
      scrubDOM(current.workspace);
      current.workspace = null;
      if (view === current) queueMicrotask(() => { if (view === current) render(); });
    });
  }
}

async function openStoredFtsHistory(pushHistory = true) {
  const current = view, focus = document.activeElement;
  const next = {
    kind: "stored_fts",
    table: "search_index",
    lifecycle: "all",
    query: "",
    ftsScope: activeScope,
    limitDraft: "25",
    after: "0",
    data: null,
    feedback: null,
  };
  if (pushHistory) remember(current, focus);
  view = next;
  await runStoredFts(next, "0");
}

async function runStoredFts(target, after = "0", accept = null, executedRequest = null) {
  const token = ++navigation;
  const ok = accept ?? (() => token === navigation && view === target);
  let req;
  if (executedRequest) {
    req = {
      op: "lexical_stored_history",
      table: executedRequest.table ?? "search_index",
      lifecycle: executedRequest.lifecycle ?? "all",
      after: String(after ?? "0"),
      limit: executedRequest.limit ?? 25,
      ...(executedRequest.query ? { query: executedRequest.query } : {}),
      ...(executedRequest.scope !== null && executedRequest.scope !== undefined
        ? { scope: executedRequest.scope }
        : {}),
    };
  } else {
    const limParsed = parseBoundedInt(target.limitDraft, 1, 100, 25, "Limit");
    if (!limParsed.ok) {
      target.feedback = limParsed.message;
      render();
      return;
    }
    req = {
      op: "lexical_stored_history",
      table: target.table ?? "search_index",
      lifecycle: target.lifecycle ?? "all",
      after: String(after ?? "0"),
      limit: limParsed.value,
      ...(target.query?.trim() ? { query: target.query.trim() } : {}),
      ...(target.ftsScope !== null && target.ftsScope !== undefined ? { scope: target.ftsScope } : {}),
    };
  }
  try {
    const data = await api(req, true, ok, { preserveViewOnFailure: true });
    if (!ok()) return;
    target.after = String(after ?? "0");
    target.data = data;
    target.feedback = null;
    render();
  } catch (error) {
    if (error.silent || !ok()) return;
    target.feedback = `Stored FTS history query did not complete (${error.message}).`;
    render();
  }
}

function renderStoredFtsHistory() {
  const current = view, { panel } = shell();
  current.workspace = panel;
  panel.append(
    el("h2", "Stored FTS shadow history"),
    el(
      "p",
      "Stored FTS shadow scan (first 4096 bytes match window) — inspects retained/inactive shadow entries under D-01; not an active serving query.",
      { class: "muted", "data-testid": "stored-fts-banner" },
    ),
  );
  const form = el("form", null, { class: "filters" });
  const tblLbl = el("label", "FTS shadow table");
  const tblSel = el("select", null, { "aria-label": "FTS shadow table" });
  for (const t of ["search_index", "search_index_edges", "search_index_v2", "property_search_index"]) {
    tblSel.append(el("option", t, { value: t }));
  }
  tblSel.value = current.table;
  tblSel.addEventListener("change", () => {
    current.table = tblSel.value;
  });
  tblLbl.append(tblSel);
  form.append(tblLbl);

  const lcLbl = el("label", "Shadow lifecycle filter");
  const lcSel = el("select", null, { "aria-label": "Shadow lifecycle filter" });
  for (const [v, t] of [
    ["all", "all"],
    ["active_only", "active_only"],
    ["superseded_only", "superseded_only"],
    ["inactive_only", "inactive_only"],
  ]) {
    lcSel.append(el("option", t, { value: v }));
  }
  lcSel.value = current.lifecycle;
  lcSel.addEventListener("change", () => {
    current.lifecycle = lcSel.value;
  });
  lcLbl.append(lcSel);
  form.append(lcLbl);

  if (isMultiScope() || current.ftsScope !== null) {
    const scLbl = el("label", "Shadow scope filter");
    const scSel = buildScopeSelect("Shadow scope filter", current.ftsScope, false);
    scSel.addEventListener("change", () => {
      current.ftsScope = decodeScopeOption(scSel.value);
      activeScope = current.ftsScope;
    });
    scLbl.append(scSel);
    form.append(scLbl);
  }
  const [qLbl, qInp] = labelInput("Shadow text filter (first 4096 bytes)", current.query);
  qInp.addEventListener("input", () => {
    current.query = qInp.value;
  });
  const [lLbl, lInp] = labelInput("Shadow page limit (1–100)", current.limitDraft);
  lInp.type = "number";
  lInp.min = "1";
  lInp.max = "100";
  lInp.addEventListener("input", () => {
    current.limitDraft = lInp.value;
  });
  form.append(qLbl, lLbl, el("button", "Inspect stored FTS", { type: "submit" }));
  form.addEventListener("submit", (ev) => {
    ev.preventDefault();
    run(() => runStoredFts(current, "0"));
  });
  panel.append(form);
  if (current.feedback) {
    panel.append(el("p", current.feedback, { role: "status", class: "warning" }));
  }

  const data = current.data;
  if (data) {
    const sc = data.scope ?? {};
    panel.append(
      el(
        "p",
        `Table ${data.request?.table} · returned ${sc.returned ?? 0} · examined ${sc.examined ?? 0} · withheld ${sc.withheld ?? 0} · ownerless ${sc.ownerless ?? 0}`,
        { "data-testid": "stored-fts-summary" },
      ),
    );
    const list = el("div", null, { class: "record-list", role: "list" });
    if (!data.items?.length) {
      list.append(el("p", "No policy-visible stored FTS shadow entries matched.", { class: "muted" }));
    }
    for (const item of data.items ?? []) {
      const card = el("article", null, { class: "fts-shadow-item", "data-testid": "stored-fts-item" });
      const metaParts = [
        `shadow id ${item.shadow_id}`,
        `cursor ${item.write_cursor ?? "invalid"}`,
        `lifecycle ${item.lifecycle_state}`,
        item.kind ? `kind ${item.kind}` : null,
        item.status ? `status ${item.status}` : null,
        item.attr_name ? `attr ${item.attr_name}` : null,
        item.redacted_by_policy ? "redacted by policy" : null,
      ].filter(Boolean);
      card.append(el("p", metaParts.join(" · "), { class: "badge" }));
      if (item.preview !== null && item.preview !== undefined) {
        card.append(el("pre", `${item.preview}${item.preview_truncated ? "…" : ""}`));
      } else {
        card.append(el("p", "Preview withheld or null.", { class: "muted" }));
      }
      vectorOrigins(card, item);
      list.append(card);
    }
    panel.append(list);
    if (sc.continuation) {
      const executedReq = data.request ?? {};
      panel.append(
        button("Next shadow page", () =>
          runStoredFts(current, sc.continuation, null, executedReq),
        ),
      );
    }
    renderExportBar(panel, current, {
      mode: "handles",
      title: "Export stored FTS results",
      buttonLabel: "Export results",
      getHandles: () => dedupeExportHandles(data.items ?? [], 500),
    });
    scope(panel, data);
    bind(data, () => {
      if (current.data !== data) return;
      scrubDOM(current.workspace);
      current.workspace = null;
      if (view === current) queueMicrotask(() => { if (view === current) render(); });
    });
  }
}

function renderExportBar(parent, current, config) {
  if (!current.exportState) {
    current.exportState = {
      destination: "",
      format: "ndjson",
      include_body_preview: false,
      max_rows: "1000",
      busy: false,
      result: null,
      error: null,
    };
  }
  const st = current.exportState;
  const handles = config.mode === "handles" ? config.getHandles() : null;
  const bar = el("section", null, {
    class: "export-bar",
    "aria-label": config.title,
    "data-testid": "filtered-export-bar",
  });
  bar.append(
    el("h3", config.title),
    el(
      "p",
      config.mode === "browse"
        ? (config.browseHint ??
          "Streams matching records under live D-01 re-evaluation to a new local file (0o600, O_EXCL, max 32 MiB).")
        : `Exports up to ${handles.length} deduplicated origin handle${handles.length === 1 ? "" : "s"} (cap 500) under per-handle D-01 re-evaluation to a new local file (0o600, O_EXCL).`,
      { class: "muted" },
    ),
  );
  const form = el("form", null, { class: "export-bar-controls" });
  const [destLbl, destInp] = labelInput("Export subset destination path", st.destination);
  destInp.placeholder = "/abs/path/to/export.ndjson";
  destInp.addEventListener("input", () => {
    st.destination = destInp.value;
  });
  const fmtLbl = el("label", "Export subset format");
  const fmtSel = el("select", null, { "aria-label": "Export subset format" });
  for (const [val, txt] of [
    ["ndjson", "NDJSON (.ndjson)"],
    ["json", "JSON (.json)"],
    ["csv", "CSV (RFC 4180, formula-safe)"],
  ]) {
    fmtSel.append(el("option", txt, { value: val }));
  }
  fmtSel.value = st.format;
  fmtSel.addEventListener("change", () => {
    st.format = fmtSel.value;
  });
  fmtLbl.append(fmtSel);

  let maxInp = null;
  if (config.mode === "browse") {
    const [mLbl, mInp] = labelInput("Export max rows (1–10000)", st.max_rows);
    mInp.type = "number";
    mInp.min = "1";
    mInp.max = "10000";
    mInp.addEventListener("input", () => {
      st.max_rows = mInp.value;
    });
    maxInp = mInp;
    form.append(destLbl, fmtLbl, mLbl);
  } else {
    form.append(destLbl, fmtLbl);
  }

  const previewRow = el("label", null, { class: "checkbox-row" });
  const previewBox = el("input", null, {
    type: "checkbox",
    "aria-label": "Include body preview (max 4096 B)",
  });
  previewBox.checked = !!st.include_body_preview;
  previewBox.addEventListener("change", () => {
    st.include_body_preview = previewBox.checked;
  });
  previewRow.append(previewBox, el("span", "Include body preview (max 4096 B)"));

  const submitBtn = el("button", st.busy ? "Exporting…" : config.buttonLabel, {
    type: "submit",
    class: "primary",
    "data-testid": "filtered-export-submit",
  });
  submitBtn.disabled = st.busy || (config.mode === "handles" && handles.length === 0);

  const statusBox = el("div", null, {
    class: "action-result",
    role: "status",
    "aria-label": "Filtered export result",
    "data-testid": "filtered-export-status",
  });
  function drawExportStatus() {
    statusBox.replaceChildren();
    if (st.busy) {
      statusBox.append(el("p", "Running bounded filtered export…", { class: "muted" }));
      return;
    }
    if (st.error) {
      statusBox.append(el("p", st.error, { class: "action-error" }));
      return;
    }
    if (st.result) {
      statusBox.append(
        el("p", formatFilteredExportSummary(st.result), {
          class: st.result.status === "complete" ? "action-ok" : "warning",
        }),
      );
    }
  }
  drawExportStatus();

  form.addEventListener("submit", (event) => {
    event.preventDefault();
    run(async () => {
      if (st.busy) return;
      const dest = destInp.value.trim();
      if (!dest) {
        st.error = "Enter an absolute destination path (existing files will not be overwritten).";
        st.result = null;
        drawExportStatus();
        return;
      }
      let maxRows = 1000;
      if (maxInp) {
        const parsed = parseBoundedInt(maxInp.value, 1, 10000, 1000, "Export max rows");
        if (!parsed.ok) {
          st.error = parsed.message;
          st.result = null;
          drawExportStatus();
          return;
        }
        maxRows = parsed.value;
      }
      const source =
        config.mode === "browse"
          ? config.buildSource()
          : { mode: "handles", handles: config.getHandles() };
      if (source.mode === "handles" && source.handles.length === 0) {
        st.error = "No policy-visible handles available to export.";
        st.result = null;
        drawExportStatus();
        return;
      }
      const req = {
        op: "filtered_export",
        destination: dest,
        format: fmtSel.value,
        source,
        include_body_preview: !!previewBox.checked,
        ...(config.mode === "browse" ? { max_rows: maxRows } : {}),
      };
      const at = epoch;
      st.busy = true;
      st.error = null;
      st.result = null;
      submitBtn.disabled = true;
      submitBtn.textContent = "Exporting…";
      drawExportStatus();
      try {
        const data = await api(req, false, () => at === epoch, {
          preserveViewOnFailure: true,
        });
        if (at !== epoch) return;
        st.result = data;
        st.error = null;
        say(formatFilteredExportSummary(data));
      } catch (error) {
        if (error.silent || at !== epoch) return;
        st.result = null;
        st.error = maintenanceErrorMessage(error.message);
      } finally {
        st.busy = false;
        if (submitBtn.isConnected) {
          submitBtn.disabled = config.mode === "handles" && config.getHandles().length === 0;
          submitBtn.textContent = config.buttonLabel;
        }
        if (statusBox.isConnected) drawExportStatus();
      }
    });
  });

  const actionsDiv = el("div", null, { class: "actions" });
  actionsDiv.append(submitBtn);
  form.append(previewRow, actionsDiv);
  bar.append(form, statusBox);
  parent.append(bar);
}

function addBookmarkFromDetail(current) {
  const rec = current?.data?.record;
  if (!rec || !["node", "edge", "current", "log"].includes(rec.class)) return;
  const keyScope = rec.scope ?? "";
  const keyEntry = rec.class === "log" ? String(rec.entry_id ?? "") : null;
  const fallbackLabel = `${rec.class} cursor ${rec.write_cursor}`;
  const rawLabel =
    rec.logical_id ??
    (rec.collection_name
      ? `${rec.collection_name}/${rec.record_key ?? rec.write_cursor}`
      : fallbackLabel);
  const label = sanitizeWorkspaceLabel(rawLabel, fallbackLabel);
  const existing = workspaceState.bookmarks.find(
    (b) =>
      b.class === rec.class &&
      b.scope === keyScope &&
      b.write_cursor === String(rec.write_cursor) &&
      (b.entry_id ?? null) === keyEntry,
  );
  const compactRecord = {
    class: rec.class,
    scope: keyScope,
    write_cursor: String(rec.write_cursor),
    entry_id: keyEntry,
    kind: rec.kind ?? null,
    logical_id: rec.logical_id ?? null,
    revision_id: rec.revision_id ?? null,
    state: rec.state ?? null,
    collection_name: rec.collection_name ?? null,
    record_key: rec.record_key ?? null,
  };
  if (existing) {
    existing.label = label;
    existing.handle = current.handle;
    existing.record = compactRecord;
    existing.status = "valid";
    existing.changes = [];
    say(`Updated bookmark "${label}" in this session (memory only).`);
    return;
  }
  if (workspaceState.bookmarks.length >= MAX_BOOKMARKS) {
    say(`Bookmark limit (${MAX_BOOKMARKS}) reached; remove a bookmark first.`);
    return;
  }
  const canonical = rec.class === "node" || rec.class === "edge";
  const expectedRevisionId = canonical
    ? boundedExpectedId(rec.revision_id, 256, rec.revision_id_bytes, false)
    : null;
  const expectedLogicalId =
    canonical && !rec.logical_id_truncated
      ? boundedExpectedId(rec.logical_id, 4096, rec.logical_id_bytes, true)
      : null;
  workspaceState.bookmarks.push({
    id: nextWorkspaceId("bm"),
    label,
    class: rec.class,
    scope: keyScope,
    write_cursor: String(rec.write_cursor),
    entry_id: keyEntry,
    expected_revision_id: expectedRevisionId,
    expected_logical_id: expectedLogicalId,
    expected_state: rec.class === "node" ? (rec.state ?? null) : null,
    expected_superseded:
      canonical ? rec.superseded_at !== null && rec.superseded_at !== undefined : null,
    status: "valid",
    changes: [],
    handle: current.handle,
    record: compactRecord,
  });
  say(`Bookmarked "${label}" in this session (memory only; save workspace file to persist).`);
}

function promoteHistoryToSaved(entry) {
  const serialized = JSON.stringify(entry.request);
  if (workspaceState.savedQueries.some((q) => JSON.stringify(q.request) === serialized)) {
    say(`Query "${entry.label}" is already saved.`);
    return;
  }
  if (workspaceState.savedQueries.length >= MAX_SAVED_QUERIES) {
    say(`Saved query limit (${MAX_SAVED_QUERIES}) reached; remove a saved query first.`);
    return;
  }
  workspaceState.savedQueries.push({
    id: nextWorkspaceId("q"),
    label: entry.label,
    op: entry.op,
    request: sanitizePortableQuery(entry.request),
  });
  say(`Saved query "${entry.label}" (memory only; save workspace file to persist).`);
  if (view?.kind === "workspaces") render();
}

async function reRunSavedQuery(entry) {
  const req = entry?.request;
  if (!req || !WORKSPACE_QUERY_OPS.has(req.op)) return;
  if (req.op === "page") {
    await page(req.class ?? "node", req.filter ?? {}, req.after ?? "0", false, req.limit ?? 50);
    return;
  }
  if (req.op === "actuation_receipts") {
    await openActuationReceipts({
      scope: req.scope ?? null,
      outcome: req.outcome ?? null,
      limit: req.limit ?? 50,
    });
    return;
  }
  if (req.op === "distributions") {
    const current = view, focus = document.activeElement;
    const next = {
      kind: "distributions",
      distClass: req.class ?? "node",
      distScope: req.scope ?? null,
      distKind: req.kind ?? "",
      distPropKey: req.property_key ?? "",
      distMaxRows: String(req.max_rows ?? 10000),
      data: null,
      feedback: null,
    };
    remember(current, focus);
    view = next;
    await runDistributions(next);
    return;
  }
  if (req.op === "lexical_stored_history") {
    const current = view, focus = document.activeElement;
    const next = {
      kind: "stored_fts",
      table: req.table ?? "search_index",
      query: req.query ?? "",
      ftsScope: req.scope ?? null,
      lifecycle: req.lifecycle ?? "all",
      after: String(req.after ?? "0"),
      limitDraft: String(req.limit ?? 25),
      data: null,
      feedback: null,
    };
    remember(current, focus);
    view = next;
    await runStoredFts(next, next.after);
    return;
  }
  if (req.op === "lexical") {
    const current = view, focus = document.activeElement, token = ++navigation;
    const declarations = await api({ op: "catalog" }, true, () => token === navigation);
    updateDiscoveredScopes(declarations);
    const data = await api(req, true, () => token === navigation);
    remember(current, focus);
    const { op: _op, ...rawRest } = structuredClone(req);
    const rest = {
      route: rawRest.route ?? "body",
      query: rawRest.query ?? "",
      property: rawRest.property ?? null,
      filter: rawRest.filter && typeof rawRest.filter === "object" ? rawRest.filter : {},
      view: rawRest.view && typeof rawRest.view === "object" ? rawRest.view : {},
      ...(rawRest.scope !== undefined ? { scope: rawRest.scope } : {}),
      ...(rawRest.collapse ? { collapse: rawRest.collapse } : {}),
      limit: rawRest.limit ?? 20,
    };
    view = {
      kind: "lexical",
      handle: null,
      source: declarations,
      declarations,
      data,
      request: rest,
      queryFeedback: null,
    };
    render();
    return;
  }
  if (req.op === "serving") {
    const current = view, focus = document.activeElement, token = ++navigation;
    const source = await api({ op: "catalog" }, true, () => token === navigation);
    updateDiscoveredScopes(source);
    const data = await api(req, true, () => token === navigation);
    remember(current, focus);
    const srvFilter =
      req.filter && typeof req.filter === "object" ? structuredClone(req.filter) : {};
    if (Array.isArray(srvFilter.attributes) && Array.isArray(srvFilter.attributes[0])) {
      const [attrName, attrValue] = srvFilter.attributes[0];
      if (typeof attrName === "string") srvFilter.attr_name = attrName;
      if (typeof attrValue === "string") srvFilter.attr_value = attrValue;
    }
    delete srvFilter.attributes;
    const preds =
      Array.isArray(req.property_predicates) && req.property_predicates.length
        ? req.property_predicates
        : Array.isArray(srvFilter.property_predicates) && srvFilter.property_predicates.length
          ? srvFilter.property_predicates
          : [];
    delete srvFilter.property_predicates;
    const srvView = req.view && typeof req.view === "object" ? structuredClone(req.view) : {};
    const graphOpts =
      req.graph_options && typeof req.graph_options === "object" ? req.graph_options : null;
    view = {
      kind: "vector",
      handle: null,
      source,
      data,
      lastRequest: structuredClone(req),
      nativeQuery: req.query ?? "",
      servingScope: req.scope ?? null,
      servingLimit: req.limit ?? 10,
      servingPredicatesDraft: preds.length ? JSON.stringify(preds) : "",
      servingUseGraphArm: !!req.use_graph_arm,
      servingCollapseByDraft: req.collapse?.collapse_by ?? "",
      servingMaxPerGroupDraft: String(req.collapse?.max_per_group ?? 1),
      servingFilter: srvFilter,
      servingView: srvView,
      servingGraphSeed: graphOpts?.graph_seed ?? "graph_fts",
      servingGraphSeedK: String(graphOpts?.graph_seed_k ?? 10),
      servingGraphEdgeKinds: Array.isArray(graphOpts?.graph_edge_kinds)
        ? graphOpts.graph_edge_kinds.join(", ")
        : "",
      servingGraphEdgePredicatesDraft:
        Array.isArray(graphOpts?.graph_edge_predicates) && graphOpts.graph_edge_predicates.length
          ? JSON.stringify(graphOpts.graph_edge_predicates)
          : "",
      servingIncludeSnippets: !!req.include_snippets,
      servingIncludeHints: !!req.include_hints,
      servingFeedback: null,
    };
    render();
  }
}

async function saveWorkspaceFile() {
  if (workspaceState.saveBusy) return;
  const dest = workspaceState.saveDestination.trim();
  if (!dest) {
    workspaceState.saveError = "Enter an absolute destination path for the workspace JSON file.";
    workspaceState.saveResult = null;
    if (view?.kind === "workspaces") render();
    return;
  }
  const liveBookmarks = workspaceState.bookmarks.filter((b) => typeof b.handle === "string" && b.handle);
  const skippedCount = workspaceState.bookmarks.length - liveBookmarks.length;
  const at = epoch;
  workspaceState.saveBusy = true;
  workspaceState.saveError = null;
  workspaceState.saveResult = null;
  if (view?.kind === "workspaces") render();
  try {
    const data = await api(
      {
        op: "workspace_save",
        destination: dest,
        saved_queries: workspaceState.savedQueries.map((q) => ({
          id: q.id,
          label: q.label,
          op: q.op,
          request: sanitizePortableQuery(q.request),
        })),
        bookmarks: liveBookmarks.map((b) => ({
          id: b.id,
          label: b.label,
          handle: b.handle,
        })),
      },
      false,
      () => at === epoch,
      { preserveViewOnFailure: true },
    );
    if (at !== epoch) return;
    workspaceState.saveResult = { ...data, skippedCount };
    workspaceState.saveError = null;
    say(`Saved workspace to ${data.path}.`);
  } catch (error) {
    if (error.silent || at !== epoch) return;
    workspaceState.saveResult = null;
    workspaceState.saveError = maintenanceErrorMessage(error.message);
  } finally {
    workspaceState.saveBusy = false;
    if (view?.kind === "workspaces") render();
  }
}

function applyValidatedWorkspace(data, sourceLabel) {
  workspaceState.savedQueries = (data.saved_queries ?? []).map((q) => ({
    id: q.id,
    label: q.label,
    op: q.op,
    request: sanitizePortableQuery(q.request),
  }));
  workspaceState.bookmarks = (data.bookmarks ?? []).map((b) => ({
    id: b.id,
    label: b.label,
    class: b.class,
    scope: b.scope,
    write_cursor: b.write_cursor,
    entry_id: b.entry_id ?? null,
    expected_revision_id: b.expected_revision_id ?? null,
    expected_logical_id: b.expected_logical_id ?? null,
    expected_state: b.expected_state ?? null,
    expected_superseded: b.expected_superseded ?? null,
    status: b.status,
    changes: Array.isArray(b.changes) ? [...b.changes] : [],
    handle: b.handle ?? null,
    record: b.record ?? null,
  }));
  workspaceState.loadResult = { ...data, sourceLabel };
  workspaceState.loadError = null;
}

async function loadWorkspaceFile() {
  if (workspaceState.loadBusy) return;
  const path = workspaceState.loadPath.trim();
  if (!path) {
    workspaceState.loadError = "Enter an absolute path to a saved workspace JSON file.";
    workspaceState.loadResult = null;
    if (view?.kind === "workspaces") render();
    return;
  }
  const at = epoch;
  workspaceState.loadBusy = true;
  workspaceState.loadError = null;
  workspaceState.loadResult = null;
  if (view?.kind === "workspaces") render();
  try {
    const data = await api(
      { op: "workspace_load", path },
      false,
      () => at === epoch,
      { preserveViewOnFailure: true },
    );
    if (at !== epoch) return;
    applyValidatedWorkspace(data, path);
    say(
      `Loaded workspace (${data.summary?.valid ?? 0} valid, ${data.summary?.changed ?? 0} changed, ${data.summary?.withheld_or_missing ?? 0} withheld/missing).`,
    );
  } catch (error) {
    if (error.silent || at !== epoch) return;
    workspaceState.loadResult = null;
    workspaceState.loadError = maintenanceErrorMessage(error.message);
  } finally {
    workspaceState.loadBusy = false;
    if (view?.kind === "workspaces") render();
  }
}

async function revalidateWorkspaceBookmarks() {
  if (workspaceState.revalidateBusy) return;
  const at = epoch;
  workspaceState.revalidateBusy = true;
  workspaceState.loadError = null;
  if (view?.kind === "workspaces") render();
  try {
    if (!lastDatabaseIdentity) {
      const cat = await api({ op: "catalog" }, false, () => at === epoch, {
        preserveViewOnFailure: true,
      });
      if (at !== epoch) return;
      updateDiscoveredScopes(cat);
    }
    const payload = {
      format: "fathomdb-inspector-workspace-v1",
      version: 1,
      database_id: lastDatabaseIdentity?.id ?? "",
      schema_version: lastDatabaseIdentity?.schema ?? 42,
      saved_at_epoch_ms: String(Date.now()),
      saved_policy: pair?.policy ?? {
        no_show_inactive: false,
        show_erased: false,
        show_payloads: false,
      },
      saved_queries: workspaceState.savedQueries.map((q) => ({
        id: q.id,
        label: sanitizeWorkspaceLabel(q.label, "query"),
        op: q.op,
        request: sanitizePortableQuery(q.request),
      })),
      bookmarks: workspaceState.bookmarks.map((b) => {
        const canonical = b.class === "node" || b.class === "edge";
        return {
          id: b.id,
          label: sanitizeWorkspaceLabel(b.label, `${b.class} cursor ${b.write_cursor}`),
          class: b.class,
          write_cursor: b.write_cursor,
          entry_id: b.class === "log" ? (b.entry_id ?? null) : null,
          scope: b.scope ?? "",
          expected_revision_id: canonical
            ? boundedExpectedId(b.expected_revision_id, 256, null, false)
            : null,
          expected_logical_id: canonical
            ? boundedExpectedId(b.expected_logical_id, 4096, null, true)
            : null,
          expected_state: b.class === "node" ? (b.expected_state ?? null) : null,
          expected_superseded: canonical ? (b.expected_superseded ?? null) : null,
        };
      }),
    };
    const data = await api(
      { op: "workspace_validate", workspace: payload },
      false,
      () => at === epoch,
      { preserveViewOnFailure: true },
    );
    if (at !== epoch) return;
    applyValidatedWorkspace(data, "Live re-validation");
    say(
      `Re-validated bookmarks (${data.summary?.valid ?? 0} valid, ${data.summary?.changed ?? 0} changed, ${data.summary?.withheld_or_missing ?? 0} withheld/missing).`,
    );
  } catch (error) {
    if (error.silent || at !== epoch) return;
    workspaceState.loadError = maintenanceErrorMessage(error.message);
  } finally {
    workspaceState.revalidateBusy = false;
    if (view?.kind === "workspaces") render();
  }
}

async function openWorkspaces(pushHistory = true) {
  const current = view, focus = document.activeElement;
  if (pushHistory && current && current.kind !== "workspaces") remember(current, focus);
  view = { kind: "workspaces", data: null };
  render();
}

function renderWorkspaces() {
  const current = view, { panel } = shell();
  current.workspace = panel;
  panel.append(
    el("h2", "Investigation workspaces"),
    el(
      "p",
      "In-session history, saved queries, and bookmarks live strictly in page memory (zero persistent browser storage). Save an explicit workspace JSON file to persist across sessions; active launch policy always governs restore.",
      { class: "muted", "data-testid": "workspaces-banner" },
    ),
  );

  // Save & Load cards
  const grid = el("div", null, { class: "workspace-grid" });

  // Save card
  const saveCard = el("section", null, { class: "workspace-card", "aria-label": "Save workspace file" });
  saveCard.append(el("h3", "Save workspace file"));
  const saveForm = el("form");
  const [saveLbl, saveInp] = labelInput("Workspace save path", workspaceState.saveDestination);
  saveInp.placeholder = "/abs/path/to/workspace.json";
  saveInp.addEventListener("input", () => {
    workspaceState.saveDestination = saveInp.value;
  });
  const saveBtn = el("button", workspaceState.saveBusy ? "Saving…" : "Save workspace file", {
    type: "submit",
    class: "primary",
    "data-testid": "workspace-save-btn",
  });
  saveBtn.disabled = workspaceState.saveBusy;
  saveForm.append(saveLbl, el("div", null, { class: "actions" }));
  saveForm.querySelector(".actions").append(saveBtn);
  saveForm.addEventListener("submit", (event) => {
    event.preventDefault();
    run(() => saveWorkspaceFile());
  });
  const saveStatus = el("div", null, {
    class: "action-result",
    role: "status",
    "aria-label": "Workspace save result",
    "data-testid": "workspace-save-status",
  });
  if (workspaceState.saveError) {
    saveStatus.append(el("p", workspaceState.saveError, { class: "action-error" }));
  } else if (workspaceState.saveResult) {
    const r = workspaceState.saveResult;
    const skippedNote =
      r.skippedCount > 0
        ? ` (${r.skippedCount} bookmark${r.skippedCount === 1 ? "" : "s"} without a live handle omitted)`
        : "";
    saveStatus.append(
      el(
        "p",
        `Saved workspace (${r.bookmarks_count} bookmark${r.bookmarks_count === 1 ? "" : "s"}, ${r.saved_queries_count} saved quer${r.saved_queries_count === 1 ? "y" : "ies"}, ${formatBytes(Number(r.bytes_written ?? 0))})${skippedNote} -> ${r.path}`,
        { class: "action-ok" },
      ),
    );
  }
  saveCard.append(saveForm, saveStatus);

  // Load & Re-validate card
  const loadCard = el("section", null, { class: "workspace-card", "aria-label": "Load workspace file" });
  loadCard.append(el("h3", "Load workspace file"));
  const loadForm = el("form");
  const [loadLbl, loadInp] = labelInput("Workspace file path", workspaceState.loadPath);
  loadInp.placeholder = "/abs/path/to/workspace.json";
  loadInp.addEventListener("input", () => {
    workspaceState.loadPath = loadInp.value;
  });
  const loadBtn = el("button", workspaceState.loadBusy ? "Loading…" : "Load workspace file", {
    type: "submit",
    class: "primary",
    "data-testid": "workspace-load-btn",
  });
  loadBtn.disabled = workspaceState.loadBusy;
  const loadActions = el("div", null, { class: "actions" });
  loadActions.append(loadBtn);
  if (workspaceState.bookmarks.length > 0) {
    const revalBtn = button(
      workspaceState.revalidateBusy ? "Re-validating…" : "Re-validate bookmarks",
      () => revalidateWorkspaceBookmarks(),
      { "data-testid": "workspace-revalidate-btn" },
    );
    revalBtn.disabled = workspaceState.revalidateBusy;
    loadActions.append(revalBtn);
  }
  loadForm.append(loadLbl, loadActions);
  loadForm.addEventListener("submit", (event) => {
    event.preventDefault();
    run(() => loadWorkspaceFile());
  });
  const loadStatus = el("div", null, {
    class: "action-result",
    role: "status",
    "aria-label": "Workspace load result",
    "data-testid": "workspace-load-status",
  });
  if (workspaceState.loadError) {
    loadStatus.append(el("p", workspaceState.loadError, { class: "action-error" }));
  } else if (workspaceState.loadResult) {
    const r = workspaceState.loadResult;
    const s = r.summary ?? {};
    loadStatus.append(
      el(
        "p",
        `Restored (${r.sourceLabel}): ${s.valid ?? 0} valid, ${s.changed ?? 0} changed, ${s.withheld_or_missing ?? 0} withheld/missing · ${s.saved_queries ?? 0} saved queries`,
        { class: "action-ok" },
      ),
    );
    if (r.policy_differs) {
      loadStatus.append(
        el(
          "p",
          "Active disclosure policy differs from the saved workspace policy; active launch policy governs restore.",
          { class: "warning" },
        ),
      );
    }
  }
  loadCard.append(loadForm, loadStatus);

  grid.append(saveCard, loadCard);
  panel.append(grid);

  // Bookmarks section
  const bmSection = el("section", null, {
    "aria-label": "Workspace bookmarks",
    "data-testid": "workspace-bookmarks",
  });
  bmSection.append(el("h3", `Bookmarks (${workspaceState.bookmarks.length} / ${MAX_BOOKMARKS})`));
  if (!workspaceState.bookmarks.length) {
    bmSection.append(
      el("p", "No bookmarks yet. Open any canonical or operational record and click Bookmark record.", {
        class: "muted",
      }),
    );
  } else {
    for (const bm of workspaceState.bookmarks) {
      const card = el("article", null, {
        class: "workspace-item",
        "data-testid": "workspace-bookmark-item",
      });
      const hdr = el("div", null, { class: "workspace-item-header" });
      hdr.append(el("h4", bm.label));
      const badgeClass =
        bm.status === "valid"
          ? "badge badge-valid"
          : bm.status === "changed"
            ? "badge badge-changed"
            : bm.status === "withheld_or_missing"
              ? "badge badge-withheld"
              : "badge badge-revalidate";
      hdr.append(
        el("span", formatBookmarkStatus(bm.status), {
          class: badgeClass,
          "data-testid": "bookmark-status",
        }),
        el(
          "span",
          `${bm.class} · cursor ${bm.write_cursor}${bm.entry_id ? ` · entry ${bm.entry_id}` : ""} · scope ${bm.scope === "" ? '""' : bm.scope}`,
          { class: "badge" },
        ),
      );
      card.append(hdr);
      if (bm.status === "changed" && bm.changes?.length) {
        card.append(
          el("p", `Detected drift: ${bm.changes.join(", ")}`, {
            class: "warning",
            "data-testid": "bookmark-changes",
          }),
        );
      } else if (bm.status === "needs_revalidate") {
        card.append(
          el("p", "Observation changed; cached preview cleared. Click Re-validate bookmarks or reload workspace.", {
            class: "muted",
          }),
        );
      } else if (bm.status === "withheld_or_missing") {
        card.append(
          el("p", "Record is withheld under active disclosure policy or no longer present at this locator.", {
            class: "muted",
          }),
        );
      }
      const rowActions = el("div", null, { class: "actions" });
      if (bm.handle) {
        rowActions.append(button(`Open ${bm.label}`, () => openDetail(bm.handle)));
      }
      rowActions.append(
        button(`Remove bookmark ${bm.label}`, () => {
          workspaceState.bookmarks = workspaceState.bookmarks.filter((x) => x.id !== bm.id);
          render();
        }),
      );
      card.append(rowActions);
      bmSection.append(card);
    }
  }
  panel.append(bmSection);

  // Saved Queries section
  const sqSection = el("section", null, {
    "aria-label": "Saved queries",
    "data-testid": "workspace-saved-queries",
  });
  sqSection.append(
    el("h3", `Saved queries (${workspaceState.savedQueries.length} / ${MAX_SAVED_QUERIES})`),
  );
  if (!workspaceState.savedQueries.length) {
    sqSection.append(
      el("p", "No saved queries yet. Save any entry from Session Query History below.", {
        class: "muted",
      }),
    );
  } else {
    for (const q of workspaceState.savedQueries) {
      const card = el("article", null, {
        class: "workspace-item",
        "data-testid": "workspace-saved-query-item",
      });
      const hdr = el("div", null, { class: "workspace-item-header" });
      hdr.append(el("h4", q.label), el("span", q.op, { class: "badge" }));
      card.append(hdr);
      const rowActions = el("div", null, { class: "actions" });
      rowActions.append(
        button(`Re-run ${q.label}`, () => reRunSavedQuery(q), {
          "data-testid": "saved-query-rerun-btn",
        }),
        button(`Remove query ${q.label}`, () => {
          workspaceState.savedQueries = workspaceState.savedQueries.filter((x) => x.id !== q.id);
          render();
        }),
      );
      card.append(rowActions);
      sqSection.append(card);
    }
  }
  panel.append(sqSection);

  // Session Query History section
  const histSection = el("section", null, {
    "aria-label": "Session query history",
    "data-testid": "workspace-history",
  });
  histSection.append(
    el("h3", `Session query history (${workspaceState.history.length} / ${MAX_SESSION_HISTORY})`),
  );
  if (!workspaceState.history.length) {
    histSection.append(
      el("p", "Run a browse, lexical, hybrid serving, distributions, stored FTS, or receipts query to record history.", {
        class: "muted",
      }),
    );
  } else {
    for (const h of workspaceState.history) {
      const card = el("article", null, {
        class: "workspace-item",
        "data-testid": "workspace-history-item",
      });
      const hdr = el("div", null, { class: "workspace-item-header" });
      hdr.append(el("h4", h.label), el("span", h.op, { class: "badge" }));
      card.append(hdr);
      const rowActions = el("div", null, { class: "actions" });
      rowActions.append(
        button(`Save query ${h.label}`, () => promoteHistoryToSaved(h), {
          "data-testid": "history-save-query-btn",
        }),
        button(`Run again ${h.label}`, () => reRunSavedQuery(h)),
      );
      card.append(rowActions);
      histSection.append(card);
    }
  }
  panel.append(histSection);
}
