// The compiler supplies the reads. The same spelling and layout functions
// also serve the JavaScript-facing util.inspect entry.

import { reduceArrayToSingleString, reduceToSingleString } from "./inspect-layout.ts";
import { formatInspectedString, inspectRemaining, isBareInspectKey, quoteString, stylizeNoColor } from "./inspect-text.ts";
import { formatISO } from "../../../ecmascript/src/date/format.ts";

/**
 * A borrowed aggregate reference usable only for identity. Compiled walks
 * pass the reference directly, including an array's original reference.
 */
interface InspectIdentity {
  readonly inspectIdentity: never;
}

class Inspection {
  seen: InspectIdentity[] = [];
  circular: InspectIdentity[] = [];
  budget: number[] = [0, 0, 0];
  depth = 2;
  currentDepth = 0;
}

export function inspectCreate(): Inspection {
  return new Inspection();
}

export function inspectArrayLimit(): number {
  return 100;
}

export function inspectEnter(state: Inspection, identity: InspectIdentity, depth: number, array: boolean, empty: boolean): string {
  if (state.seen.includes(identity)) {
    let index = state.circular.indexOf(identity);
    if (index < 0) {
      index = state.circular.length;
      state.circular.push(identity);
    }
    return `[Circular *${index + 1}]`;
  }
  if (empty) return array ? "[]" : "{}";
  if (depth > state.depth) return array ? "[Array]" : "[Object]";
  state.seen.push(identity);
  state.currentDepth = depth;
  return "";
}

export function inspectArrayLeave(
  state: Inspection,
  identity: InspectIdentity,
  depth: number,
  output: string[],
  padStart: boolean,
  hasMore: boolean,
): string {
  state.seen.pop();
  const index = state.circular.indexOf(identity);
  const base = index < 0 ? "" : `<ref *${index + 1}>`;
  const result = reduceArrayToSingleString(
    { indentationLvl: depth * 2, breakLength: 80, currentDepth: state.currentDepth, compact: 3, colors: false },
    output,
    base,
    "[",
    "]",
    depth,
    padStart,
    hasMore,
  );
  const budget = (state.budget[depth] ?? 0) + result.length;
  state.budget[depth] = budget;
  if (budget > 2 ** 27) state.depth = -1;
  return result;
}

export function inspectProperty(key: string, value: string): string {
  return `${isBareInspectKey(key) ? key : quoteString(key)}: ${value}`;
}

export function inspectObjectLeave(
  state: Inspection,
  identity: InspectIdentity,
  depth: number,
  output: string[],
): string {
  return inspectLabelledFinish(state, identity, depth, output, "", "{");
}

export function inspectDictionaryEnter(
  state: Inspection,
  identity: InspectIdentity,
  depth: number,
  empty: boolean,
  nullPrototype: boolean,
): string {
  const early = inspectEnter(state, identity, depth, false, empty);
  if (!nullPrototype) return early;
  if (early === "{}") return "[Object: null prototype] {}";
  if (early === "[Object]") return "[Object: null prototype]";
  return early;
}

export function inspectDictionaryLeave(
  state: Inspection,
  identity: InspectIdentity,
  depth: number,
  output: string[],
  nullPrototype: boolean,
): string {
  return inspectLabelledFinish(state, identity, depth, output, nullPrototype ? "[Object: null prototype]" : "", "{");
}

export function inspectString(value: string, depth: number): string {
  return formatInspectedString(value, 10000, 80, depth * 2, stylizeNoColor);
}

export function inspectDate(time: number): string {
  return Number.isNaN(time) ? "Invalid Date" : formatISO(time);
}

export function inspectCallable(kind: string, name: string, bound: boolean): string {
  if (bound && kind !== "Function") return `[Function: ${name}] ${kind}`;
  return name === "" ? `[${kind} (anonymous)]` : `[${kind}: ${name}]`;
}

export function inspectConstructor(name: string): string {
  return name === "" ? "[class (anonymous)]" : `[class ${name}]`;
}

export function inspectDerivedConstructor(name: string, base: string): string {
  return `[class ${name === "" ? "(anonymous)" : name} extends ${base}]`;
}

export function inspectRegExpWithIndex(
  state: Inspection,
  depth: number,
  text: string,
  index: string,
): string {
  if (depth > state.depth) return text;
  return reduceToSingleString(
    { indentationLvl: depth * 2, breakLength: 80, currentDepth: depth, compact: 3, colors: false },
    [`[lastIndex]: ${index}`],
    text,
    "{",
    "}",
    depth,
  );
}

export function inspectHole(count: number): string {
  return `<${count} empty item${count === 1 ? "" : "s"}>`;
}

export function inspectLabelledFinish(
  state: Inspection,
  identity: InspectIdentity,
  depth: number,
  output: string[],
  label: string,
  open: string,
): string {
  state.seen.pop();
  const index = state.circular.indexOf(identity);
  const reference = index < 0 ? "" : `<ref *${index + 1}>`;
  const base = reference === "" ? label : label === "" ? reference : `${reference} ${label}`;
  const result = reduceToSingleString(
    { indentationLvl: depth * 2, breakLength: 80, currentDepth: state.currentDepth, compact: 3, colors: false },
    output,
    base,
    open,
    "}",
    depth,
  );
  const budget = (state.budget[depth] ?? 0) + result.length;
  state.budget[depth] = budget;
  if (budget > 2 ** 27) state.depth = -1;
  return result;
}

export function inspectNamedEnter(
  state: Inspection,
  identity: InspectIdentity,
  depth: number,
  name: string,
  prefix: string,
  empty: boolean,
): string {
  const early = inspectEnter(state, identity, depth, false, empty);
  if (early === "{}") return `${prefix} {}`;
  if (early === "[Object]") return `[${name}]`;
  return early;
}

export function inspectNamedLeave(
  state: Inspection,
  identity: InspectIdentity,
  depth: number,
  output: string[],
  prefix: string,
): string {
  return inspectLabelledFinish(state, identity, depth, output, "", `${prefix} {`);
}

export function inspectErrorLeave(
  state: Inspection,
  identity: InspectIdentity,
  depth: number,
  output: string[],
  header: string,
): string {
  return inspectLabelledFinish(state, identity, depth, output, header, "{");
}

export { inspectCollectionLabel, inspectEmptyCollection, inspectErrorHeader, inspectMapEntry, inspectRemaining, inspectSymbolProperty } from "./inspect-text.ts";

export function inspectViewDisplayName(name: string, base: string): string {
  return name === "" ? base : `${name} [${base}]`;
}

export function inspectViewLabel(name: string, base: string, length: number): string {
  return name === "" ? `${base}(${length})` : `${name}(${length}) [${base}]`;
}

export function inspectViewEnter(
  state: Inspection,
  identity: InspectIdentity,
  depth: number,
  name: string,
  prefix: string,
  empty: boolean,
): string {
  const early = inspectEnter(state, identity, depth, true, empty);
  if (early === "[]") return prefix + " []";
  if (early === "[Array]") return "[" + name + "]";
  return early;
}

export function inspectViewLeave(
  state: Inspection,
  depth: number,
  output: string[],
  prefix: string,
  remaining: number,
): string {
  state.seen.pop();
  if (remaining > 0) output.push(inspectRemaining(remaining));
  return inspectViewLayout(state, depth, output, prefix, true, remaining > 0);
}

function inspectViewLayout(
  state: Inspection,
  depth: number,
  output: string[],
  prefix: string,
  padStart: boolean,
  hasMore: boolean,
): string {
  return reduceArrayToSingleString(
    { indentationLvl: depth * 2, breakLength: 80, currentDepth: state.currentDepth, compact: 3, colors: false },
    output,
    "",
    prefix + " [",
    "]",
    depth,
    padStart,
    hasMore,
  );
}

export function inspectHiddenViewLeave(
  state: Inspection,
  depth: number,
  output: string[],
  prefix: string,
  remaining: number,
  width: number,
  length: number,
  byteLength: number,
  byteOffset: number,
  bufferLength: number,
): string {
  state.seen.pop();
  if (remaining > 0) output.push(inspectRemaining(remaining));
  output.push(
    "[BYTES_PER_ELEMENT]: " + width,
    "[length]: " + length,
    "[byteLength]: " + byteLength,
    "[byteOffset]: " + byteOffset,
    "[buffer]: ArrayBuffer { [byteLength]: " + bufferLength + " }",
  );
  return inspectViewLayout(state, depth, output, prefix, false, remaining > 0);
}

export function inspectByte(byte: number): string {
  const hex = "0123456789abcdef";
  return hex.charAt(byte >>> 4) + hex.charAt(byte & 15);
}

export function inspectBufferLeave(
  state: Inspection,
  identity: InspectIdentity,
  depth: number,
  bytes: string[],
  length: number,
  remaining: number,
  name: string,
): string {
  let contents = bytes.join(" ");
  if (remaining > 0) contents += ` ... ${remaining} more byte${remaining === 1 ? "" : "s"}`;
  return inspectNamedLeave(state, identity, depth, [
    "[Uint8Contents]: <" + contents + ">",
    "[byteLength]: " + length,
  ], name);
}

export function inspectDetachedBufferLeave(
  state: Inspection,
  identity: InspectIdentity,
  depth: number,
  name: string,
): string {
  return inspectNamedLeave(state, identity, depth, ["(detached)", "[byteLength]: 0"], name);
}

export function inspectCreateAtDepth(depth: number): Inspection {
  const state = inspectCreate();
  state.depth = depth;
  return state;
}

export function inspectHiddenArrayLeave(
  state: Inspection,
  identity: InspectIdentity,
  depth: number,
  output: string[],
  padStart: boolean,
  hasMore: boolean,
  length: number,
): string {
  output.push("[length]: " + length);
  return inspectArrayLeave(state, identity, depth, output, padStart, hasMore);
}

export { formatScan, formatStep, formatChunk } from "./format-scan.ts";
