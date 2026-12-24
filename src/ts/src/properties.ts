// Private typed property & lossless 64-bit integer codec for the TypeScript SDK.

import type {
  NativePropertyEntry,
  NativePropertyPredicateInput,
  NativePropertyScalarInput,
} from "./binding.js";
import { InvalidFilterError, WriteValidationError } from "./errors.js";
import { validateFfiString } from "./validation.js";

/** Scalar value stored in an inline property map or predicate. */
export type PropertyValue = string | number | boolean | bigint;

/** Canonical typed property map keyed by property name. */
export type PropertyMap = Record<string, PropertyValue>;

/** Entity class targeted by a declared property projection (`"node"` or `"edge"`). */
export type PropertyEntityClass = "node" | "edge";

/** Closed scalar comparison operator for {@link PropertyPredicate}. */
export type PropertyComparisonOp = "eq" | "ne" | "lt" | "lte" | "gt" | "gte";

/** Closed typed scalar comparison predicate evaluated over declared properties. */
export interface PropertyPredicate {
  key: string;
  op: PropertyComparisonOp;
  value: PropertyValue;
}

/** Closed non-empty homogeneous scalar membership predicate (`op: "in"`, `ADR #111`). */
export interface PropertyInPredicate {
  key: string;
  op: "in";
  values: readonly PropertyValue[];
}

/** Bounded conjunctive predicate group (`op: "and"`, `1..=8` branches, `ADR #111`). */
export interface PropertyAndGroup {
  op: "and";
  predicates: readonly PropertyPredicateExpr[];
}

/** Bounded disjunctive predicate group (`op: "or"`, `1..=8` branches, `ADR #111`). */
export interface PropertyOrGroup {
  op: "or";
  predicates: readonly PropertyPredicateExpr[];
}

/** Closed typed F3 property predicate expression (`Compare | In | And | Or`). */
export type PropertyPredicateExpr =
  | PropertyPredicate
  | PropertyInPredicate
  | PropertyAndGroup
  | PropertyOrGroup;

const I64_MIN = -(1n << 63n);
const I64_MAX = (1n << 63n) - 1n;
const MIN_SAFE_BIGINT = BigInt(Number.MIN_SAFE_INTEGER);
const MAX_SAFE_BIGINT = BigInt(Number.MAX_SAFE_INTEGER);
const VALID_OPS = new Set<string>(["eq", "ne", "lt", "lte", "gt", "gte"]);
const ORDER_OPS = new Set<string>(["lt", "lte", "gt", "gte"]);

function encodePropertyScalar(
  value: unknown,
  asFilter: boolean,
): Omit<NativePropertyEntry, "key"> {
  const fail = (msg: string, reason: string): never => {
    throw asFilter
      ? new InvalidFilterError(msg)
      : new WriteValidationError(msg, { field: "properties", reason });
  };
  if (typeof value === "boolean") {
    return { valueType: "bool", boolVal: value };
  }
  if (typeof value === "bigint") {
    if (value < I64_MIN || value > I64_MAX) {
      fail("integer property value out of signed 64-bit range", "int_out_of_range");
    }
    return { valueType: "int", intVal: value.toString() };
  }
  if (typeof value === "number") {
    if (!Number.isFinite(value)) {
      fail("float property value must be finite", "non_finite_float");
    }
    if (Object.is(value, -0)) {
      return { valueType: "float", floatVal: 0 };
    }
    if (Number.isSafeInteger(value)) {
      return { valueType: "int", intVal: String(value) };
    }
    return { valueType: "float", floatVal: value };
  }
  if (typeof value === "string") {
    validateFfiString(value);
    if (value.includes("\x1e")) {
      fail(
        "property string value must not contain record separator bytes",
        "record_separator_in_value",
      );
    }
    return { valueType: "string", stringVal: value };
  }
  return fail(
    "property value must be string, number, bigint, or boolean",
    "invalid_property_value_type",
  );
}

/**
 * Validate and encode an optional caller `properties` object into a JSON-safe
 * lossless wire envelope for `nativeEngine.write` / `nativeEngine.actuate`.
 */
export function encodePropertiesForWrite(props: unknown): unknown {
  if (props === undefined || props === null) return null;
  if (typeof props !== "object" || Array.isArray(props)) {
    throw new WriteValidationError("properties must be an object or null", {
      field: "properties",
      reason: "expected_object_or_null",
    });
  }
  const entries: NativePropertyEntry[] = [];
  for (const [key, val] of Object.entries(props as Record<string, unknown>)) {
    validateFfiString(key);
    if (key.length === 0) {
      throw new WriteValidationError("property key must not be empty", {
        field: "properties",
        reason: "empty_property_key",
      });
    }
    if (key.includes("\x1e")) {
      throw new WriteValidationError("property key must not contain record separator bytes", {
        field: "properties",
        reason: "record_separator_in_key",
      });
    }
    const encoded = encodePropertyScalar(val, false);
    entries.push({ key, ...encoded });
  }
  if (entries.length === 0) return null;
  return { __fdb_props_v1__: entries };
}

/** Encode one write batch item, translating any `properties` map losslessly. */
export function prepareWriteBatchItem(item: unknown): unknown {
  if (item === null || typeof item !== "object" || Array.isArray(item)) return item;
  const obj = item as Record<string, unknown>;
  if ("node" in obj && obj.node !== null && typeof obj.node === "object" && !Array.isArray(obj.node)) {
    const inner = obj.node as Record<string, unknown>;
    if ("properties" in inner) {
      return { ...obj, node: { ...inner, properties: encodePropertiesForWrite(inner.properties) } };
    }
    return item;
  }
  if ("edge" in obj && obj.edge !== null && typeof obj.edge === "object" && !Array.isArray(obj.edge)) {
    const inner = obj.edge as Record<string, unknown>;
    if ("properties" in inner) {
      return { ...obj, edge: { ...inner, properties: encodePropertiesForWrite(inner.properties) } };
    }
    return item;
  }
  if ("properties" in obj) {
    return { ...obj, properties: encodePropertiesForWrite(obj.properties) };
  }
  return item;
}

/** Encode one actuation batch, translating any record `properties` map losslessly. */
export function prepareActuationBatch(request: unknown): unknown {
  if (request === null || typeof request !== "object" || Array.isArray(request)) return request;
  const req = request as Record<string, unknown>;
  if (!Array.isArray(req.operations)) return request;
  let changed = false;
  const operations = req.operations.map((op) => {
    if (op === null || typeof op !== "object" || Array.isArray(op)) return op;
    const opObj = op as Record<string, unknown>;
    if (
      opObj.record !== null &&
      typeof opObj.record === "object" &&
      !Array.isArray(opObj.record) &&
      "properties" in (opObj.record as Record<string, unknown>)
    ) {
      changed = true;
      const rec = opObj.record as Record<string, unknown>;
      return {
        ...opObj,
        record: { ...rec, properties: encodePropertiesForWrite(rec.properties) },
      };
    }
    return op;
  });
  return changed ? { ...req, operations } : request;
}

/** Decode lossless native `PropertyEntry[]` into a JS `PropertyMap | null`. */
export function decodeNativeProperties(
  entries: NativePropertyEntry[] | null | undefined,
): PropertyMap | null {
  if (!entries || entries.length === 0) return null;
  const out: PropertyMap = {};
  for (const entry of entries) {
    switch (entry.valueType) {
      case "string":
        out[entry.key] = entry.stringVal ?? "";
        break;
      case "bool":
        out[entry.key] = Boolean(entry.boolVal);
        break;
      case "float": {
        const f = entry.floatVal ?? 0;
        out[entry.key] = Object.is(f, -0) ? 0 : f;
        break;
      }
      case "int": {
        const bi = BigInt(entry.intVal ?? "0");
        out[entry.key] =
          bi >= MIN_SAFE_BIGINT && bi <= MAX_SAFE_BIGINT ? Number(bi) : bi;
        break;
      }
      default:
        break;
    }
  }
  return Object.keys(out).length === 0 ? null : out;
}

function decodeNativeScalar(s: NativePropertyScalarInput): PropertyValue {
  switch (s.valueType) {
    case "string":
      return s.stringVal ?? "";
    case "bool":
      return Boolean(s.boolVal);
    case "float": {
      const f = s.floatVal ?? 0;
      return Object.is(f, -0) ? 0 : f;
    }
    case "int": {
      const bi = BigInt(s.intVal ?? "0");
      return bi >= MIN_SAFE_BIGINT && bi <= MAX_SAFE_BIGINT ? Number(bi) : bi;
    }
    default:
      return s.stringVal ?? "";
  }
}

function assertClosedKeys(obj: Record<string, unknown>, allowed: readonly string[]): void {
  for (const k of Object.keys(obj)) {
    if (!allowed.includes(k)) {
      throw new InvalidFilterError(`unexpected key ${JSON.stringify(k)} in property predicate`);
    }
  }
}

function encodePropertyPredicateNode(
  pred: PropertyPredicateExpr,
  depth: number,
  budget: { terms: number; binds: number },
): NativePropertyPredicateInput {
  if (typeof pred !== "object" || pred === null || Array.isArray(pred)) {
    throw new InvalidFilterError("property predicate must be an object");
  }
  const obj = pred as unknown as Record<string, unknown>;
  const op = obj.op;
  if (typeof op !== "string") {
    throw new InvalidFilterError("property predicate op must be a string");
  }
  if (op === "and" || op === "or") {
    assertClosedKeys(obj, ["op", "predicates"]);
    const nextDepth = depth + 1;
    if (nextDepth > 2) {
      throw new InvalidFilterError("property predicate group exceeds maximum nesting depth of 2");
    }
    if (!Array.isArray(obj.predicates)) {
      throw new InvalidFilterError("property predicate boolean group requires predicates array");
    }
    if (obj.predicates.length === 0) {
      throw new InvalidFilterError("property predicate boolean group must be non-empty");
    }
    if (obj.predicates.length > 8) {
      throw new InvalidFilterError("property predicate boolean group exceeds maximum of 8 branches");
    }
    return {
      op,
      predicates: obj.predicates.map((child) =>
        encodePropertyPredicateNode(child as PropertyPredicateExpr, nextDepth, budget),
      ),
    };
  }
  if (op === "in") {
    assertClosedKeys(obj, ["key", "op", "values"]);
    budget.terms += 1;
    if (budget.terms > 64) {
      throw new InvalidFilterError("property predicate expression exceeds maximum of 64 leaf terms");
    }
    if (typeof obj.key !== "string") {
      throw new InvalidFilterError("property predicate key must be a string");
    }
    validateFfiString(obj.key);
    if (obj.key.length === 0 || obj.key.includes("\x1e")) {
      throw new InvalidFilterError(
        "property predicate key must be non-empty and contain no record separator bytes",
      );
    }
    if (!Array.isArray(obj.values)) {
      throw new InvalidFilterError("property `in` predicate requires values array");
    }
    if (obj.values.length === 0) {
      throw new InvalidFilterError("property `in` predicate values must be non-empty");
    }
    if (obj.values.length > 64) {
      throw new InvalidFilterError("property `in` predicate exceeds maximum cardinality of 64 items");
    }
    budget.binds += obj.values.length;
    if (budget.binds > 512) {
      throw new InvalidFilterError("property predicate expression exceeds maximum of 512 bind values");
    }
    const encodedValues: NativePropertyScalarInput[] = obj.values.map((v) =>
      encodePropertyScalar(v, true),
    );
    const firstType = encodedValues[0]!.valueType;
    for (let i = 1; i < encodedValues.length; i += 1) {
      if (encodedValues[i]!.valueType !== firstType) {
        throw new InvalidFilterError(
          "property `in` predicate values must be homogeneous scalar types",
        );
      }
    }
    return {
      key: obj.key,
      op: "in",
      values: encodedValues,
    };
  }
  if (!VALID_OPS.has(op)) {
    throw new InvalidFilterError(
      `unknown property predicate op ${JSON.stringify(op)}; expected eq/ne/lt/lte/gt/gte/in/and/or`,
    );
  }
  assertClosedKeys(obj, ["key", "op", "value"]);
  budget.terms += 1;
  budget.binds += 1;
  if (budget.terms > 64) {
    throw new InvalidFilterError("property predicate expression exceeds maximum of 64 leaf terms");
  }
  if (budget.binds > 512) {
    throw new InvalidFilterError("property predicate expression exceeds maximum of 512 bind values");
  }
  if (typeof obj.key !== "string") {
    throw new InvalidFilterError("property predicate key must be a string");
  }
  validateFfiString(obj.key);
  if (obj.key.length === 0 || obj.key.includes("\x1e")) {
    throw new InvalidFilterError(
      "property predicate key must be non-empty and contain no record separator bytes",
    );
  }
  if (typeof obj.value === "boolean" && ORDER_OPS.has(op)) {
    throw new InvalidFilterError("ordering operators are invalid for boolean properties");
  }
  const scalar = encodePropertyScalar(obj.value, true);
  return {
    key: obj.key,
    op,
    ...scalar,
  };
}

/** Validate and encode a public `PropertyPredicateExpr` into N-API input shape. */
export function encodePropertyPredicate(
  pred: PropertyPredicateExpr,
): NativePropertyPredicateInput {
  return encodePropertyPredicateNode(pred, 0, { terms: 0, binds: 0 });
}

/** Validate and encode a top-level list of `PropertyPredicateExpr` with shared tree budgets. */
export function encodePropertyPredicates(
  preds: readonly PropertyPredicateExpr[],
): NativePropertyPredicateInput[] {
  const budget = { terms: 0, binds: 0 };
  return preds.map((pred) => encodePropertyPredicateNode(pred, 0, budget));
}

function decodeNativePropertyPredicateNode(p: NativePropertyPredicateInput): PropertyPredicateExpr {
  if (p.op === "and") {
    return {
      op: "and",
      predicates: (p.predicates ?? []).map(decodeNativePropertyPredicateNode),
    };
  }
  if (p.op === "or") {
    return {
      op: "or",
      predicates: (p.predicates ?? []).map(decodeNativePropertyPredicateNode),
    };
  }
  if (p.op === "in") {
    return {
      key: p.key ?? "",
      op: "in",
      values: (p.values ?? []).map(decodeNativeScalar),
    };
  }
  return {
    key: p.key ?? "",
    op: p.op as PropertyComparisonOp,
    value: decodeNativeScalar({
      valueType: p.valueType ?? "string",
      stringVal: p.stringVal,
      intVal: p.intVal,
      floatVal: p.floatVal,
      boolVal: p.boolVal,
    }),
  };
}

/** Decode native `PropertyPredicateInput[]` back into public `PropertyPredicateExpr[]`. */
export function decodeNativePropertyPredicates(
  preds: NativePropertyPredicateInput[] | null | undefined,
): PropertyPredicateExpr[] | undefined {
  if (!preds || preds.length === 0) return undefined;
  return preds.map(decodeNativePropertyPredicateNode);
}

/**
 * Parse JSON while preserving exact 64-bit signed integers outside
 * `Number.MIN_SAFE_INTEGER..=Number.MAX_SAFE_INTEGER` as `bigint` and
 * normalizing `-0` to `0`.
 */
export function parseLosslessJson(text: string): unknown {
  return JSON.parse(text, ((
    _key: string,
    value: unknown,
    context?: { source?: string },
  ): unknown => {
    if (typeof value === "number") {
      if (Object.is(value, -0)) return 0;
      const src = context?.source;
      if (
        typeof src === "string" &&
        /^-?(?:0|[1-9][0-9]*)$/.test(src) &&
        !Number.isSafeInteger(value)
      ) {
        const bi = BigInt(src);
        if (bi >= I64_MIN && bi <= I64_MAX) return bi;
      }
    }
    return value;
  }) as (this: unknown, key: string, value: unknown) => unknown);
}

/**
 * Serialize JSON-compatible values including `bigint` (exact JSON integer
 * digits) and emitting `-0` as `"0.0"` so float scalar tags are preserved
 * across JSON wire boundaries (matching `encodePropertyScalar(-0)`).
 */
export function stringifyLosslessJson(value: unknown): string {
  if (value === null) return "null";
  if (typeof value === "boolean") return value ? "true" : "false";
  if (typeof value === "bigint") return value.toString();
  if (typeof value === "number") {
    if (!Number.isFinite(value)) return "null";
    return Object.is(value, -0) ? "0.0" : String(value);
  }
  if (typeof value === "string") return JSON.stringify(value);
  if (Array.isArray(value)) {
    return `[${value.map((item) => (item === undefined ? "null" : stringifyLosslessJson(item))).join(",")}]`;
  }
  if (typeof value === "object") {
    const parts: string[] = [];
    for (const [k, v] of Object.entries(value as Record<string, unknown>)) {
      if (v === undefined) continue;
      parts.push(`${JSON.stringify(k)}:${stringifyLosslessJson(v)}`);
    }
    return `{${parts.join(",")}}`;
  }
  return "null";
}

/** Validate an optional JSON-decoded property map inside graph / evidence wire responses. */
export function validateWireProperties(
  value: unknown,
  path: string,
  refuse: (reason: string, fieldPath: string) => never,
): PropertyMap | undefined {
  if (value === undefined) return undefined;
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    refuse("graph_corrupt", path);
  }
  const out: PropertyMap = {};
  for (const [k, v] of Object.entries(value as Record<string, unknown>)) {
    if (k.length === 0 || k.includes("\0") || k.includes("\x1e")) {
      refuse("graph_corrupt", path);
    }
    if (typeof v === "boolean") {
      out[k] = v;
    } else if (typeof v === "bigint") {
      if (v < I64_MIN || v > I64_MAX) refuse("graph_corrupt", `${path}/${k}`);
      out[k] = v;
    } else if (typeof v === "number") {
      if (!Number.isFinite(v)) refuse("graph_corrupt", `${path}/${k}`);
      out[k] = Object.is(v, -0) ? 0 : v;
    } else if (typeof v === "string") {
      if (v.includes("\0") || v.includes("\x1e")) refuse("graph_corrupt", `${path}/${k}`);
      out[k] = v;
    } else {
      refuse("graph_corrupt", `${path}/${k}`);
    }
  }
  return Object.keys(out).length === 0 ? undefined : out;
}
