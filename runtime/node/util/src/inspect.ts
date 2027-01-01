// `util.inspect`, node `lib/internal/util/inspect.js`.
//
// What `console.log` prints for anything that is not a string, what an
// assertion diff is built from, and what several error messages embed. Its
// output is not decorative: node's own tests compare against it exactly, so the
// spacing, the quoting and the line-breaking are all part of the contract.
//
// The line-breaking rule is the part that looks arbitrary and is not. Short
// collections stay on one line; anything past the break length, or with more
// than six entries, goes one entry per line. That is upstream's
// `reduceToSingleString`, and matching it is most of matching node's output.

import {
  isAnyArrayBuffer,
  isBigInt64Array,
  isBigUint64Array,
  isBoxedPrimitive,
  isDate,
  isDataView,
  isFloat16Array,
  isFloat32Array,
  isFloat64Array,
  isInt16Array,
  isInt32Array,
  isInt8Array,
  isMap,
  isRegExp,
  isSet,
  isStringObject,
  isTypedArray,
  isUint16Array,
  isUint32Array,
  isUint8Array,
  isWeakMap,
  isWeakSet,
  isUint8ClampedArray,
  type TypedArray,
} from "./types.ts";
import { reduceArrayToSingleString, reduceToSingleString } from "./inspect-layout.ts";
import { formatBigInt, formatInspectedString, formatNumber, inspectCollectionLabel, inspectEmptyCollection, inspectErrorHeader, inspectMapEntry, inspectRemaining, isBareInspectKey, quoteString, stylizeNoColor, type StyleType, type Stylize } from "./inspect-text.ts";
export { formatBigInt, formatNumber, quoteString, stylizeNoColor, type StyleType, type Stylize } from "./inspect-text.ts";

import { isArrayIndexKey, isURLValue } from "./value-shape.ts";

/**
 * The symbol an object defines to render itself, upstream
 * `lib/internal/util/inspect.js`.
 *
 * `Buffer` uses it to print `<Buffer 78 79 7a>` rather than a list of byte
 * values, which is the difference between a readable log line and forty
 * numbers.
 */
export const customInspectSymbol = Symbol.for("nodejs.util.inspect.custom");

/**
 * The style names `inspect` asks for, and the colour each maps to.
 *
 * Two tables rather than one because both are public and mutable. The fields
 * Node defines are explicit, fixed-layout fields here: mutating one is visible
 * to the next `inspect` call without pretending the compiled object has an
 * arbitrary string-key property map.
 */
export const inspectStyles = {
  special: "cyan",
  number: "yellow",
  bigint: "yellow",
  boolean: "yellow",
  undefined: "grey",
  null: "bold",
  string: "green",
  symbol: "green",
  date: "magenta",
  // `name` is deliberately unstyled: a key is not a value.
  regexp: "red",
  module: "underline",
};

/**
 * ANSI codes by name. Each is the pair that turns the style on and off --
 * `[31, 39]` for red -- because a nested style has to restore the outer one
 * rather than reset everything.
 */
export type InspectColor = [number, number];

export interface InspectColors {
  reset: InspectColor;
  bold: InspectColor;
  dim: InspectColor;
  italic: InspectColor;
  underline: InspectColor;
  blink: InspectColor;
  inverse: InspectColor;
  hidden: InspectColor;
  strikethrough: InspectColor;
  doubleunderline: InspectColor;
  black: InspectColor;
  red: InspectColor;
  green: InspectColor;
  yellow: InspectColor;
  blue: InspectColor;
  magenta: InspectColor;
  cyan: InspectColor;
  white: InspectColor;
  bgBlack: InspectColor;
  bgRed: InspectColor;
  bgGreen: InspectColor;
  bgYellow: InspectColor;
  bgBlue: InspectColor;
  bgMagenta: InspectColor;
  bgCyan: InspectColor;
  bgWhite: InspectColor;
  framed: InspectColor;
  overlined: InspectColor;
  gray: InspectColor;
  grey: InspectColor;
  blackBright: InspectColor;
  redBright: InspectColor;
  greenBright: InspectColor;
  yellowBright: InspectColor;
  blueBright: InspectColor;
  magentaBright: InspectColor;
  cyanBright: InspectColor;
  whiteBright: InspectColor;
  bgGray: InspectColor;
  bgGrey: InspectColor;
  bgBlackBright: InspectColor;
  bgRedBright: InspectColor;
  bgGreenBright: InspectColor;
  bgYellowBright: InspectColor;
  bgBlueBright: InspectColor;
  bgMagentaBright: InspectColor;
  bgCyanBright: InspectColor;
  bgWhiteBright: InspectColor;
  faint: InspectColor;
  crossedout: InspectColor;
  strikeThrough: InspectColor;
  crossedOut: InspectColor;
  conceal: InspectColor;
  swapColors: InspectColor;
  swapcolors: InspectColor;
  doubleUnderline: InspectColor;
}

export const inspectColors: InspectColors = {
  reset: [0, 0],
  bold: [1, 22],
  dim: [2, 22],
  italic: [3, 23],
  underline: [4, 24],
  blink: [5, 25],
  inverse: [7, 27],
  hidden: [8, 28],
  strikethrough: [9, 29],
  doubleunderline: [21, 24],
  black: [30, 39],
  red: [31, 39],
  green: [32, 39],
  yellow: [33, 39],
  blue: [34, 39],
  magenta: [35, 39],
  cyan: [36, 39],
  white: [37, 39],
  bgBlack: [40, 49],
  bgRed: [41, 49],
  bgGreen: [42, 49],
  bgYellow: [43, 49],
  bgBlue: [44, 49],
  bgMagenta: [45, 49],
  bgCyan: [46, 49],
  bgWhite: [47, 49],
  framed: [51, 54],
  overlined: [53, 55],
  gray: [90, 39],
  grey: [90, 39],
  blackBright: [90, 39],
  redBright: [91, 39],
  greenBright: [92, 39],
  yellowBright: [93, 39],
  blueBright: [94, 39],
  magentaBright: [95, 39],
  cyanBright: [96, 39],
  whiteBright: [97, 39],
  bgGray: [100, 49],
  bgGrey: [100, 49],
  bgBlackBright: [100, 49],
  bgRedBright: [101, 49],
  bgGreenBright: [102, 49],
  bgYellowBright: [103, 49],
  bgBlueBright: [104, 49],
  bgMagentaBright: [105, 49],
  bgCyanBright: [106, 49],
  bgWhiteBright: [107, 49],
  faint: [2, 22],
  crossedout: [9, 29],
  strikeThrough: [9, 29],
  crossedOut: [9, 29],
  conceal: [8, 28],
  swapColors: [7, 27],
  swapcolors: [7, 27],
  doubleUnderline: [21, 24],
};

/** Every public color name Node defines, including its non-enumerable aliases. */
export const inspectColorNames: readonly string[] = [
  "reset", "bold", "dim", "italic", "underline", "blink", "inverse",
  "hidden", "strikethrough", "doubleunderline", "black", "red", "green",
  "yellow", "blue", "magenta", "cyan", "white", "bgBlack", "bgRed",
  "bgGreen", "bgYellow", "bgBlue", "bgMagenta", "bgCyan", "bgWhite",
  "framed", "overlined", "gray", "grey", "blackBright", "redBright",
  "greenBright", "yellowBright", "blueBright", "magentaBright",
  "cyanBright", "whiteBright", "bgGray", "bgGrey", "bgBlackBright",
  "bgRedBright", "bgGreenBright", "bgYellowBright", "bgBlueBright",
  "bgMagentaBright", "bgCyanBright", "bgWhiteBright", "faint",
  "crossedout", "strikeThrough", "crossedOut", "conceal", "swapColors",
  "swapcolors", "doubleUnderline",
];

/**
 * Fixed-layout lookup for Node's known color names.
 *
 * Each branch reads the live public field, so assigning a different pair to a
 * known name remains observable. An unknown name cannot be represented as a
 * field in NTS and therefore deliberately returns `undefined`.
 */
export function inspectColorCodes(name: string): InspectColor | undefined {
  switch (name) {
    case "reset": return inspectColors.reset;
    case "bold": return inspectColors.bold;
    case "dim": return inspectColors.dim;
    case "italic": return inspectColors.italic;
    case "underline": return inspectColors.underline;
    case "blink": return inspectColors.blink;
    case "inverse": return inspectColors.inverse;
    case "hidden": return inspectColors.hidden;
    case "strikethrough": return inspectColors.strikethrough;
    case "doubleunderline": return inspectColors.doubleunderline;
    case "black": return inspectColors.black;
    case "red": return inspectColors.red;
    case "green": return inspectColors.green;
    case "yellow": return inspectColors.yellow;
    case "blue": return inspectColors.blue;
    case "magenta": return inspectColors.magenta;
    case "cyan": return inspectColors.cyan;
    case "white": return inspectColors.white;
    case "bgBlack": return inspectColors.bgBlack;
    case "bgRed": return inspectColors.bgRed;
    case "bgGreen": return inspectColors.bgGreen;
    case "bgYellow": return inspectColors.bgYellow;
    case "bgBlue": return inspectColors.bgBlue;
    case "bgMagenta": return inspectColors.bgMagenta;
    case "bgCyan": return inspectColors.bgCyan;
    case "bgWhite": return inspectColors.bgWhite;
    case "framed": return inspectColors.framed;
    case "overlined": return inspectColors.overlined;
    case "gray": return inspectColors.gray;
    case "grey": return inspectColors.gray;
    case "blackBright": return inspectColors.gray;
    case "redBright": return inspectColors.redBright;
    case "greenBright": return inspectColors.greenBright;
    case "yellowBright": return inspectColors.yellowBright;
    case "blueBright": return inspectColors.blueBright;
    case "magentaBright": return inspectColors.magentaBright;
    case "cyanBright": return inspectColors.cyanBright;
    case "whiteBright": return inspectColors.whiteBright;
    case "bgGray": return inspectColors.bgGray;
    case "bgGrey": return inspectColors.bgGray;
    case "bgBlackBright": return inspectColors.bgGray;
    case "bgRedBright": return inspectColors.bgRedBright;
    case "bgGreenBright": return inspectColors.bgGreenBright;
    case "bgYellowBright": return inspectColors.bgYellowBright;
    case "bgBlueBright": return inspectColors.bgBlueBright;
    case "bgMagentaBright": return inspectColors.bgMagentaBright;
    case "bgCyanBright": return inspectColors.bgCyanBright;
    case "bgWhiteBright": return inspectColors.bgWhiteBright;
    case "faint": return inspectColors.dim;
    case "crossedout": return inspectColors.strikethrough;
    case "strikeThrough": return inspectColors.strikethrough;
    case "crossedOut": return inspectColors.strikethrough;
    case "conceal": return inspectColors.hidden;
    case "swapColors": return inspectColors.inverse;
    case "swapcolors": return inspectColors.inverse;
    case "doubleUnderline": return inspectColors.doubleunderline;
    default: return undefined;
  }
}

/** Read a live, statically declared `inspect.styles` field. */
function inspectStyleName(styleType: StyleType): string | undefined {
  switch (styleType) {
    case "special": return inspectStyles.special;
    case "number": return inspectStyles.number;
    case "bigint": return inspectStyles.bigint;
    case "boolean": return inspectStyles.boolean;
    case "undefined": return inspectStyles.undefined;
    case "null": return inspectStyles.null;
    case "string": return inspectStyles.string;
    case "symbol": return inspectStyles.symbol;
    case "date": return inspectStyles.date;
    case "regexp": return inspectStyles.regexp;
    case "module": return inspectStyles.module;
    case "name": return undefined;
  }
}

export function stylizeWithColor(str: string, styleType: StyleType): string {
  const style = inspectStyleName(styleType);
  if (style !== undefined) {
    const color = inspectColorCodes(style);
    if (color !== undefined) {
      return `\u001b[${color[0]}m${str}\u001b[${color[1]}m`;
    }
  }
  return str;
}

export interface InspectOptions {
  depth?: number | null;
  colors?: boolean;
  /**
   * Node's `showHidden` reports every non-enumerable own property. This
   * profile reports the ones it can name statically -- an array's `length` and
   * a typed array's five -- and not a function's
   * `[name]`, `[arguments]`, `[caller]` or `[prototype]`, which are the
   * function metadata §13 refuses. A differential against node found the array
   * case as 101 divergences through `%o`, which is `showHidden` with a depth
   * of 4; the function case is a refusal and stays one.
   *
   * A boxed `String` is the one remaining gap: node prints
   * `[String: 'hi'] { [length]: 2 }` and this prints the label alone, because
   * the boxed-primitive path returns early when there are no enumerable keys.
   * Measured, not assumed, and left rather than plumbed -- `%o` on a boxed
   * primitive is not a thing anyone does, and the early return is what keeps
   * the ordinary case from growing a `{}`.
   */
  showHidden?: boolean;
  breakLength?: number;
  compact?: number | boolean;
  sorted?: boolean;
  maxArrayLength?: number | null;
  maxStringLength?: number | null;
  numericSeparator?: boolean;
  getters?: boolean | "get" | "set";
  customInspect?: boolean;
}

interface ResolvedInspectOptions extends Required<
  Omit<InspectOptions, "depth" | "maxArrayLength" | "maxStringLength">
> {
  depth: number | null;
  maxArrayLength: number | null;
  maxStringLength: number | null;
}

interface Context extends ResolvedInspectOptions {
  indentationLvl: number;
  seen: object[];
  circular: Map<object, number>;
  /** Rendered bytes per indentation level, for Node's runaway-output guard. */
  budget: number[];
  /** The deepest recursion reached so far, for the `compact` rule below. */
  currentDepth: number;
  /** Colour, or the identity. Chosen once per `inspect` call. */
  stylize: Stylize;
}

interface InspectableObject {
  readonly [key: string]: unknown;
}

function isInspectableObject(value: unknown): value is InspectableObject {
  return value !== null && (typeof value === "object" || typeof value === "function");
}

/**
 * The module's defaults, and *mutable*: node exposes this as
 * `util.inspect.defaultOptions` and programs change it to set a depth or turn
 * on colours globally. `inspect` and `format` both read it at call time, so a
 * change takes effect on the next call rather than needing every caller to
 * pass an option through.
 */
export const inspectDefaultOptions: ResolvedInspectOptions = {
  depth: 2,
  colors: false,
  showHidden: false,
  breakLength: 80,
  compact: 3,
  sorted: false,
  maxArrayLength: 100,
  maxStringLength: 10000,
  numericSeparator: false,
  getters: false,
  customInspect: true,
};

export function inspect(value: unknown, options?: InspectOptions | boolean): string {
  const settings: InspectOptions =
    typeof options === "boolean" ? { showHidden: options } : (options ?? {});
  const ctx: Context = {
    ...inspectDefaultOptions,
    ...settings,
    indentationLvl: 0,
    seen: [],
    circular: new Map(),
    budget: [],
    currentDepth: 0,
    // Chosen once, so that every piece of output goes through the same
    // function and a nested value cannot end up coloured differently from the
    // one containing it.
    stylize: stylizeNoColor,
  };
  if (ctx.colors) {
    ctx.stylize = stylizeWithColor;
  }
  return formatValue(ctx, value, 0);
}

/**
 * The primitive state carried by a supported boxed value.
 *
 * Node colors the whole label when it stands alone. Once own fields follow,
 * the label is the unstyled base and only those field values carry styles.
 */
function formatBoxedPrimitive(
  ctx: Context,
  value: String | Number | Boolean,
  standalone: boolean,
): string {
  const wrapped = value.valueOf();
  let label: string;
  let style: StyleType;
  if (typeof wrapped === "string") {
    const formatted = formatString(ctx, wrapped);
    const plain = ctx.colors ? withoutInspectColors(formatted) : formatted;
    label = `[String: ${plain}]`;
    style = "string";
  } else if (typeof wrapped === "number") {
    label = `[Number: ${formatNumber(wrapped, ctx.numericSeparator)}]`;
    style = "number";
  } else {
    label = `[Boolean: ${String(wrapped)}]`;
    style = "boolean";
  }
  return standalone ? ctx.stylize(label, style) : label;
}

function formatString(ctx: Context, value: string): string {
  return formatInspectedString(value, ctx.maxStringLength ?? Infinity,
    ctx.compact === true ? Infinity : ctx.breakLength, ctx.indentationLvl, ctx.stylize);
}

function formatPrimitive(ctx: Context, value: unknown): string | undefined {
  switch (typeof value) {
    case "string":
      return formatString(ctx, value);
    case "number":
      return ctx.stylize(formatNumber(value, ctx.numericSeparator), "number");
    case "bigint":
      return ctx.stylize(formatBigInt(value, ctx.numericSeparator), "bigint");
    case "boolean":
      return ctx.stylize(String(value), "boolean");
    case "undefined":
      return ctx.stylize("undefined", "undefined");
    case "symbol":
      return ctx.stylize(value.toString(), "symbol");
    default:
      return value === null ? ctx.stylize("null", "null") : undefined;
  }
}

function functionLabel(): string {
  // A compiled function is a C function pointer, not an object carrying its
  // source spelling, `.name`, or class syntax. Those observations are §13.
  return "[Function]";
}

function formatValue(ctx: Context, value: unknown, recurseTimes: number): string {
  const primitive = formatPrimitive(ctx, value);
  if (primitive !== undefined) {
    return primitive;
  }
  if (typeof value === "function") {
    const label = ctx.stylize(functionLabel(), "special");
    return isInspectableObject(value)
      ? formatWithKeys(ctx, value, recurseTimes, label, ["{", "}"], [])
      : label;
  }
  return isInspectableObject(value) ? formatObject(ctx, value, recurseTimes) : "";
}

function formatObject(ctx: Context, value: InspectableObject, recurseTimes: number): string {
  // A cycle: mark it and stop. Node numbers the reference so a reader can see
  // which object it points back to.
  if (ctx.seen.includes(value)) {
    let index = ctx.circular.get(value);
    if (index === undefined) {
      index = ctx.circular.size + 1;
      ctx.circular.set(value, index);
    }
    return ctx.stylize(`[Circular *${index}]`, "special");
  }

  if (isDate(value)) {
    const base = ctx.stylize(
      Number.isNaN(value.getTime()) ? "Invalid Date" : value.toISOString(),
      "date",
    );
    if (Object.keys(value).length === 0) return base;
  }
  if (isRegExp(value)) {
    const base = ctx.stylize(String(value), "regexp");
    if (Object.keys(value).length === 0) return base;
  }
  if (value instanceof Error) {
    const base = formatError(value, ctx.indentationLvl);
    // `hiddenErrorKeys` and not just `Object.keys`: an error whose only extra
    // is a non-enumerable `cause` has no enumerable keys at all, and returning
    // early here would drop the cause before anything could print it.
    if (Object.keys(value).length === 0 && hiddenErrorKeys(value).length === 0) return base;
  }
  if (isBoxedPrimitive(value)) {
    const wrapped = value.valueOf();
    const base = formatBoxedPrimitive(ctx, value, true);
    const keys = Object.keys(value);
    let hasNamedKey = false;
    for (const key of keys) {
      if (typeof wrapped !== "string" || !isArrayIndexKey(key)) {
        hasNamedKey = true;
        break;
      }
    }
    if (!hasNamedKey) return base;
  }
  if (isURLValue(value) && Object.keys(value).length === 0) {
    // With custom inspection disabled, this is Node's URL fallback. NTS does
    // not dynamically discover arbitrary symbol hooks; recognizing this
    // statically known built-in still keeps URL diagnostics meaningful.
    return value.href;
  }

  const depthReached = ctx.depth !== null && recurseTimes > ctx.depth;
  if (depthReached) {
    if (Array.isArray(value)) {
      return value.length === 0 && Object.keys(value).length === 0 ? "[]" : ctx.stylize("[Array]", "special");
    }
    const collection = isMap(value) ? "Map" : isSet(value) ? "Set" : "";
    if ((isMap(value) || isSet(value)) && value.size === 0 && Object.keys(value).length === 0) {
      return inspectEmptyCollection(collection);
    }
    const name = collection || inspectConstructorName(value);
    if (collection === "" && name !== "" && Object.keys(value).length === 0) {
      return `${name} {}`;
    }
    return ctx.stylize(`[${name || "Object"}]`, "special");
  }

  ctx.seen.push(value);
  // Set *after* the depth cut-off above: a child that was truncated to
  // `[Object]` never recursed, so it must not count towards how deep this
  // subtree goes. Counting it would push every parent onto multiple lines.
  ctx.currentDepth = recurseTimes;
  let result: string;
  try {
    result = formatByShape(ctx, value, recurseTimes);
  } finally {
    ctx.seen.pop();
  }

  // Pinned upstream `formatValue`: once one nesting level has produced more
  // than 2^27 characters, later siblings render only their depth marker. This
  // is a work bound as well as a string-size bound; without it a wide graph of
  // shared subtrees can occupy the event loop long after the useful output is
  // already enormous. An array indexed by static indentation depth replaces
  // upstream's dynamically keyed budget object.
  const budgetIndex = Math.floor(ctx.indentationLvl / 2);
  const newLength = (ctx.budget[budgetIndex] ?? 0) + result.length;
  ctx.budget[budgetIndex] = newLength;
  if (newLength > 2 ** 27) {
    ctx.depth = -1;
  }
  return result;
}

function typedArrayName(value: TypedArray): string {
  if (isUint8Array(value)) return "Uint8Array";
  if (isUint8ClampedArray(value)) return "Uint8ClampedArray";
  if (isUint16Array(value)) return "Uint16Array";
  if (isUint32Array(value)) return "Uint32Array";
  if (isInt8Array(value)) return "Int8Array";
  if (isInt16Array(value)) return "Int16Array";
  if (isInt32Array(value)) return "Int32Array";
  if (isFloat16Array(value)) return "Float16Array";
  if (isFloat32Array(value)) return "Float32Array";
  if (isFloat64Array(value)) return "Float64Array";
  if (isBigInt64Array(value)) return "BigInt64Array";
  if (isBigUint64Array(value)) return "BigUint64Array";
  return "TypedArray";
}

function formatByShape(ctx: Context, value: InspectableObject, recurseTimes: number): string {
  if (Array.isArray(value)) {
    return formatWithKeys(
      ctx,
      value,
      recurseTimes,
      "",
      ["[", "]"],
      indented(ctx, () => formatArrayEntries(ctx, value, recurseTimes)),
      ctx.showHidden ? ["length"] : [],
    );
  }
  if (isTypedArray(value)) {
    const label = `${typedArrayName(value)}(${value.length})`;
    const entries: string[] = [];
    const limit = ctx.maxArrayLength ?? value.length;
    for (let i = 0; i < Math.min(value.length, limit); i++) {
      const item = value[i];
      if (typeof item === "bigint") {
        entries.push(ctx.stylize(formatBigInt(item, ctx.numericSeparator), "bigint"));
      } else if (typeof item === "number") {
        entries.push(ctx.stylize(formatNumber(item, ctx.numericSeparator), "number"));
      }
    }
    if (value.length > limit) {
      entries.push(`... ${value.length - limit} more item${value.length - limit > 1 ? "s" : ""}`);
    }
    if (ctx.showHidden) {
      // Node's order, which is the declaration order of these properties
      // rather than anything alphabetical. Appended to `entries` rather than
      // passed as hidden keys because `[buffer]` needs its own spelling: node
      // suppresses an ArrayBuffer's `[Uint8Contents]` when it is reached
      // *through* a typed array, having just printed those same bytes as the
      // elements. Formatting it generically printed them twice.
      entries.push(
        `${ctx.stylize("[BYTES_PER_ELEMENT]", "string")}: ${
          ctx.stylize(formatNumber(value.BYTES_PER_ELEMENT), "number")
        }`,
        `${ctx.stylize("[length]", "string")}: ${
          ctx.stylize(formatNumber(value.length), "number")
        }`,
        `${ctx.stylize("[byteLength]", "string")}: ${
          ctx.stylize(formatNumber(value.byteLength), "number")
        }`,
        `${ctx.stylize("[byteOffset]", "string")}: ${
          ctx.stylize(formatNumber(value.byteOffset), "number")
        }`,
        `${ctx.stylize("[buffer]", "string")}: ArrayBuffer { ${
          ctx.stylize("[byteLength]", "string")
        }: ${ctx.stylize(formatNumber(value.buffer.byteLength), "number")} }`,
      );
    }
    return formatWithKeys(ctx, value, recurseTimes, label, ["[", "]"], entries);
  }
  if (isDate(value)) {
    const label = ctx.stylize(
      Number.isNaN(value.getTime()) ? "Invalid Date" : value.toISOString(),
      "date",
    );
    return formatWithKeys(ctx, value, recurseTimes, label, ["{", "}"], []);
  }
  if (isRegExp(value)) {
    return formatWithKeys(
      ctx,
      value,
      recurseTimes,
      ctx.stylize(String(value), "regexp"),
      ["{", "}"],
      [],
    );
  }
  if (value instanceof Error) {
    return formatWithKeys(
      ctx,
      value,
      recurseTimes,
      formatError(value, ctx.indentationLvl),
      ["{", "}"],
      [],
      hiddenErrorKeys(value),
    );
  }
  if (isBoxedPrimitive(value)) {
    return formatWithKeys(
      ctx,
      value,
      recurseTimes,
      formatBoxedPrimitive(ctx, value, false),
      ["{", "}"],
      [],
    );
  }
  if (isURLValue(value)) {
    return formatWithKeys(ctx, value, recurseTimes, value.href, ["{", "}"], []);
  }
  // `WeakRef` and `FinalizationRegistry` have no contents to show -- node
  // prints the brand and empty braces -- but the brand is the whole point: a
  // bare `{}` tells a reader nothing about what they are holding. Recognised
  // by `instanceof` against the real classes, which is an ordinary test rather
  // than a metaobject observation.
  if (value instanceof WeakRef) {
    return formatWithKeys(ctx, value, recurseTimes, "WeakRef", ["{", "}"], []);
  }
  if (value instanceof FinalizationRegistry) {
    return formatWithKeys(ctx, value, recurseTimes, "FinalizationRegistry", ["{", "}"], []);
  }
  if (isWeakMap(value)) {
    return formatWithKeys(
      ctx,
      value,
      recurseTimes,
      "WeakMap",
      ["{", "}"],
      [ctx.stylize("<items unknown>", "special")],
    );
  }
  if (isWeakSet(value)) {
    return formatWithKeys(
      ctx,
      value,
      recurseTimes,
      "WeakSet",
      ["{", "}"],
      [ctx.stylize("<items unknown>", "special")],
    );
  }
  if (isMap(value)) {
    const limit = Math.max(0, ctx.maxArrayLength ?? value.size);
    const entries = indented(ctx, () => {
      const formatted: string[] = [];
      for (const [key, entryValue] of value) {
        if (formatted.length >= limit) break;
        formatted.push(inspectMapEntry(
          formatValue(ctx, key, recurseTimes + 1),
          formatValue(ctx, entryValue, recurseTimes + 1),
        ));
      }
      return formatted;
    });
    if (value.size > limit) entries.push(inspectRemaining(value.size - limit));
    return formatWithKeys(ctx, value, recurseTimes, inspectCollectionLabel("Map", value.size), ["{", "}"], entries);
  }
  if (isSet(value)) {
    const limit = Math.max(0, ctx.maxArrayLength ?? value.size);
    const entries = indented(ctx, () => {
      const formatted: string[] = [];
      for (const entryValue of value) {
        if (formatted.length >= limit) break;
        formatted.push(formatValue(ctx, entryValue, recurseTimes + 1));
      }
      return formatted;
    });
    if (value.size > limit) entries.push(inspectRemaining(value.size - limit));
    return formatWithKeys(ctx, value, recurseTimes, inspectCollectionLabel("Set", value.size), ["{", "}"], entries);
  }
  if (isAnyArrayBuffer(value)) {
    const name = value instanceof ArrayBuffer ? "ArrayBuffer" : "SharedArrayBuffer";
    let bytes: Uint8Array | undefined;
    try {
      bytes = new Uint8Array(value);
    } catch {
      bytes = undefined;
    }

    let contents: string;
    if (bytes === undefined) {
      contents = ctx.stylize("(detached)", "special");
    } else {
      const requestedLength = ctx.maxArrayLength ?? bytes.length;
      const end = Math.min(bytes.length, requestedLength);
      const shownLength = Number.isNaN(end) ? 0 : Math.trunc(end);
      if (shownLength < 0) {
        throw new RangeError("Index out of range");
      }
      const formattedBytes = new Array<string>(shownLength);
      let index = 0;
      for (const byte of bytes) {
        if (index === shownLength) break;
        formattedBytes[index] = byte.toString(16).padStart(2, "0");
        index += 1;
      }
      const remaining = bytes.length - requestedLength;
      contents = `${ctx.stylize("[Uint8Contents]", "special")}: <${
        formattedBytes.join(" ")
      }${
        remaining > 0 ? ` ... ${remaining} more byte${remaining > 1 ? "s" : ""}` : ""
      }>`;
    }
    const entries = [
      contents,
      `${ctx.stylize("[byteLength]", "string")}: ${
        ctx.stylize(formatNumber(value.byteLength), "number")
      }`,
    ];
    return formatWithKeys(ctx, value, recurseTimes, name, ["{", "}"], entries);
  }
  if (isDataView(value)) {
    return formatDataView(ctx, value, recurseTimes);
  }

  return formatWithKeys(ctx, value, recurseTimes, inspectConstructorName(value), ["{", "}"], []);
}

/** The JS value's prototype supplies the display name for the source entry. */
function inspectConstructorName(value: object): string {
  let prototype = Object.getPrototypeOf(value) as object | null;
  while (prototype !== null) {
    const constructor: unknown = Object.getOwnPropertyDescriptor(prototype, "constructor")?.value;
    if (typeof constructor === "function" && constructor.name !== "") {
      return constructor.name === "Object" ? "" : constructor.name;
    }
    prototype = Object.getPrototypeOf(prototype) as object | null;
  }
  return "";
}

function formatDataView(
  ctx: Context,
  value: DataView & InspectableObject,
  recurseTimes: number,
): string {
  const buffer = value.buffer;
  let byteLength: number;
  let byteOffset: number | undefined;
  let detached = false;
  try {
    byteLength = value.byteLength;
    byteOffset = value.byteOffset;
  } catch {
    // The DataView accessors throw after its buffer is detached. Node falls
    // back to the buffer's remaining observable state for these fields.
    byteLength = buffer.byteLength;
    byteOffset = undefined;
    detached = true;
  }

  // Pinned Node exposes the two failed extra-property reads as two additional
  // indentation levels in this exact edge case; its own inspect suite asserts
  // that layout. Keep the offset local so it cannot affect a containing value.
  const indentationOffset = detached ? 4 : 0;
  ctx.indentationLvl += indentationOffset;
  try {
    const entries = indented(ctx, () => [
      `${ctx.stylize("[byteLength]", "string")}: ${
        ctx.stylize(formatNumber(byteLength), "number")
      }`,
      `${ctx.stylize("[byteOffset]", "string")}: ${
        byteOffset === undefined
          ? ctx.stylize("undefined", "undefined")
          : ctx.stylize(formatNumber(byteOffset), "number")
      }`,
      `${ctx.stylize("[buffer]", "string")}: ${
        formatValue(ctx, buffer, recurseTimes + 1)
      }`,
    ]);
    return formatWithKeys(ctx, value, recurseTimes, "DataView", ["{", "}"], entries);
  } finally {
    ctx.indentationLvl -= indentationOffset;
  }
}

/** Run `body` one indentation level deeper, and put the level back after. */
function indented<T>(ctx: Context, body: () => T): T {
  ctx.indentationLvl += 2;
  try {
    return body();
  } finally {
    ctx.indentationLvl -= 2;
  }
}

function formatArrayEntries(ctx: Context, value: unknown[], recurseTimes: number): string[] {
  const entries: string[] = [];
  const limit = ctx.maxArrayLength ?? value.length;
  const shown = Math.min(value.length, limit);
  for (let i = 0; i < shown; i++) {
    // A hole is not `undefined`; node reports the run of them.
    if (!Object.hasOwn(value, i)) {
      let end = i;
      while (end < shown && !Object.hasOwn(value, end)) end++;
      entries.push(ctx.stylize(`<${end - i} empty item${end - i > 1 ? "s" : ""}>`, "undefined"));
      i = end - 1;
      continue;
    }
    entries.push(formatValue(ctx, value[i], recurseTimes + 1));
  }
  const remaining = value.length - shown;
  if (remaining > 0) {
    entries.push(`... ${remaining} more item${remaining > 1 ? "s" : ""}`);
  }
  return entries;
}

/** An error prints as its stack, with any own properties appended. */
function formatError(err: Error, indentation: number): string {
  const stack = err.stack;
  if (typeof err.name !== "string" || typeof err.message !== "string") {
    return typeof stack === "string" && stack.length > 0 ? stack : `[${err.name}: ${err.message}]`;
  }
  const constructor = inspectConstructorName(err) || "Error";
  const header = inspectErrorHeader(constructor, err.name, err.message);
  const original = inspectErrorHeader(err.name, err.name, err.message);
  if (typeof stack !== "string" || stack.length === 0 || stack === original) return `[${header}]`;
  const rendered = original !== "" && stack.startsWith(`${original}\n`) ? header + stack.slice(original.length) : stack;
  return indentation === 0 ? rendered : rendered.replaceAll("\n", `\n${" ".repeat(indentation)}`);
}

/**
 * The named properties of `value`, appended to the caller-owned `output`,
 * then wrapped in `braces` with `base` in front.
 *
 * Array indices are skipped because they were already formatted as entries;
 * every other enumerable string field is printed as `key: value`.
 * Descriptor state, hidden fields, and dynamically discovered symbol fields
 * are §13 host-object observations and are not part of compiled inspection.
 */
function formatWithKeys(
  ctx: Context,
  value: InspectableObject,
  recurseTimes: number,
  base: string,
  braces: [string, string],
  output: string[],
  /**
   * Own keys `Object.keys` does not report, spelled in brackets.
   *
   * The bracket is not decoration: it is how node distinguishes a key it had
   * to know about from one the object advertises. Everything here is a key
   * this module named on purpose, so the distinction survives without reading
   * a descriptor.
   */
  hiddenKeys: readonly string[] = [],
): string {
  const isArrayLike = Array.isArray(value) || isTypedArray(value) || isStringObject(value);

  let keys = Object.keys(value);
  if (isArrayLike) {
    const named: string[] = [];
    for (const key of keys) {
      if (!isArrayIndexKey(key)) named.push(key);
    }
    keys = named;
  }
  if (ctx.sorted) {
    // Node's `sorted: true` uses Array's default UTF-16 ordering. Locale
    // collation is observably different for mixed punctuation and digits.
    keys.sort();
    if (isMap(value) || isSet(value)) {
      output.sort();
    }
  }

  ctx.indentationLvl += 2;
  try {
    for (const key of keys) {
      // Inlined rather than calling `formatProperty`, because this line is on
      // the recursion path: every level of a nested structure costs a frame
      // here, and node's equivalent chain is shorter than ours was. See the
      // note on `formatValue` about why that is measured rather than assumed.
      output.push(`${formatKey(ctx, key)}: ${formatValue(ctx, value[key], recurseTimes + 1)}`);
    }
    for (const key of hiddenKeys) {
      output.push(
        `[${key}]: ${formatValue(ctx, value[key], recurseTimes + 1)}`,
      );
    }
  } finally {
    ctx.indentationLvl -= 2;
  }

  if (output.length === 0) {
    // A function with no own properties is just its label: `[Function: foo]`,
    // not `[Function: foo] {}`.
    if (typeof value === "function") {
      return base;
    }
    // `[]`, `{}`, `Foo {}` — an empty collection stays on one line whatever
    // its label.
    return base ? `${base} ${braces[0]}${braces[1]}` : `${braces[0]}${braces[1]}`;
  }

  const marker = ctx.circular.get(value);
  const reference = marker === undefined ? "" : ctx.stylize(`<ref *${marker}>`, "special");
  const open = base === "" ? braces[0] : `${base} ${braces[0]}`;
  if (!isArrayLike) return reduceToSingleString(ctx, output, reference, open, braces[1], recurseTimes);
  let padStart = true;
  if (output.length > 6) {
    for (let index = 0; index < output.length; index++) {
      const item = value[String(index)];
      if (typeof item !== "number" && typeof item !== "bigint") {
        padStart = false;
        break;
      }
    }
  }
  const last = output.at(-1);
  const hasMore = last !== undefined && last.startsWith("... ");
  return reduceArrayToSingleString(ctx, output, reference, open, braces[1],
    recurseTimes, padStart, hasMore);
}

/**
 * How a key is spelled, upstream `formatProperty`.
 *
 * An identifier prints bare and any other field name is quoted.
 */
/**
 * The own keys of an error that `Object.keys` does not report.
 *
 * `cause` and `errors` are set by the constructor as non-enumerable, so an
 * error printed from its enumerable keys alone loses exactly the part a reader
 * needs: what it was caused by, or what an `AggregateError` aggregates. Node
 * adds these two to the key list by name and prints them bracketed, which is
 * how it spells a key that is not enumerable.
 *
 * Named rather than discovered. Reading a descriptor is not available here,
 * and these are the only two node adds -- so a `cause` the program assigned
 * itself is enumerable, appears in `Object.keys`, and is printed unbracketed,
 * which is also what node does.
 */
function hiddenErrorKeys(value: InspectableObject): string[] {
  const own = Object.keys(value);
  const hidden: string[] = [];
  if (Object.hasOwn(value, "cause") && !own.includes("cause")) hidden.push("cause");
  if (
    Object.hasOwn(value, "errors") &&
    !own.includes("errors") &&
    Array.isArray(value["errors"])
  ) {
    hidden.push("errors");
  }
  return hidden;
}

function formatKey(ctx: Context, key: string): string {
  return isBareInspectKey(key)
    ? ctx.stylize(key, "name")
    : ctx.stylize(quoteString(key), "string");
}

/** Remove only the SGR color pairs emitted by `stylizeWithColor`. */
function withoutInspectColors(value: string): string {
  let plain = "";
  let start = 0;
  let index = 0;
  while (index < value.length) {
    if (value.charCodeAt(index) !== 27 || value[index + 1] !== "[") {
      index += 1;
      continue;
    }
    let end = index + 2;
    while (end < value.length) {
      const code = value.charCodeAt(end);
      if (code === 109) {
        plain += value.slice(start, index);
        index = end + 1;
        start = index;
        break;
      }
      if ((code < 48 || code > 57) && code !== 59) {
        index += 1;
        break;
      }
      end += 1;
    }
    if (end >= value.length) index += 1;
  }
  return start === 0 ? value : plain + value.slice(start);
}
