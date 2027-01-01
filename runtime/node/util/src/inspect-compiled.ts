// The compiler supplies the reads. The same spelling and layout functions
// also serve the JavaScript-facing util.inspect entry.

import { reduceToSingleString } from "./inspect-layout.ts";
import { formatInspectedString, isBareInspectKey, quoteString, stylizeNoColor } from "./inspect-text.ts";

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

export function inspectLeave(
  state: Inspection,
  identity: InspectIdentity,
  depth: number,
  output: string[],
  array: boolean,
  padStart: boolean,
  hasMore: boolean,
): string {
  state.seen.pop();
  const index = state.circular.indexOf(identity);
  const base = index < 0 ? "" : `<ref *${index + 1}>`;
  const result = reduceToSingleString(
    { indentationLvl: depth * 2, breakLength: 80, currentDepth: state.currentDepth, compact: 3, colors: false },
    output,
    base,
    array ? "[" : "{",
    array ? "]" : "}",
    array,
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

export function inspectString(value: string, depth: number): string {
  return formatInspectedString(value, 10000, 80, depth * 2, stylizeNoColor);
}

export function inspectHole(count: number): string {
  return `<${count} empty item${count === 1 ? "" : "s"}>`;
}

function inspectLabelledFinish(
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
    false,
    depth,
    false,
    false,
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

export { inspectCollectionLabel, inspectEmptyCollection, inspectErrorHeader, inspectMapEntry, inspectRemaining } from "./inspect-text.ts";
