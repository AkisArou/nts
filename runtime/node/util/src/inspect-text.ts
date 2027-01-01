// Shared spelling of primitive values and property names for util.inspect and console.

export type StyleType =
  | "special"
  | "number"
  | "bigint"
  | "boolean"
  | "undefined"
  | "null"
  | "string"
  | "symbol"
  | "date"
  | "regexp"
  | "module"
  | "name";

/** What every piece of output goes through. The colourless one is the default. */
export type Stylize = (str: string, styleType: StyleType) => string;

export function stylizeNoColor(str: string): string {
  return str;
}

/** `'it'`, `"it's"`, `` `both ' and "` `` — node prefers the quote needing least escaping. */
export function quoteString(str: string): string {
  let quote = "'";
  if (str.includes("'")) {
    if (!str.includes('"')) {
      quote = '"';
    } else if (!str.includes("`") && !str.includes("${")) {
      quote = "`";
    }
  }

  const quoteCode = quote.charCodeAt(0);
  let escaped = "";
  let last = 0;
  for (let i = 0; i < str.length; i++) {
    const code = str.charCodeAt(i);
    let replacement: string | undefined;
    if (code === quoteCode) {
      replacement = `\\${quote}`;
    } else if (code === 0x5c) {
      replacement = "\\\\";
    } else if (code < 0x20 || (code >= 0x7f && code <= 0x9f)) {
      replacement = escapeControlCharacter(code);
    } else if (code >= 0xd800 && code <= 0xdfff) {
      if (code <= 0xdbff && i + 1 < str.length) {
        const trailing = str.charCodeAt(i + 1);
        if (trailing >= 0xdc00 && trailing <= 0xdfff) {
          i++;
          continue;
        }
      }
      replacement = `\\u${code.toString(16)}`;
    }

    if (replacement !== undefined) {
      escaped += `${str.slice(last, i)}${replacement}`;
      last = i + 1;
    }
  }
  if (last !== str.length) {
    escaped += str.slice(last);
  }
  return `${quote}${escaped}${quote}`;
}

export function inspectSymbolProperty(key: string, value: string): string {
  let escaped = "";
  for (let i = 0; i < key.length; i++) {
    const code = key.charCodeAt(i);
    if (code === 0x5c) {
      escaped += "\\\\";
    } else if (code < 0x20 || (code >= 0x7f && code <= 0x9f)) {
      escaped += escapeControlCharacter(code);
    } else {
      escaped += key.charAt(i);
    }
  }
  return escaped + ": " + value;
}

function escapeControlCharacter(code: number): string {
  switch (code) {
    case 0x08:
      return "\\b";
    case 0x09:
      return "\\t";
    case 0x0a:
      return "\\n";
    case 0x0c:
      return "\\f";
    case 0x0d:
      return "\\r";
    default: {
      const hex = code.toString(16).toUpperCase();
      return `\\x${hex.length === 1 ? `0${hex}` : hex}`;
    }
  }
}

/**
 * Digit groups from the right: `118_059_162`. Node `lib/internal/util/inspect.js`.
 * Only under `numericSeparator`, which is off by default.
 */
function addSeparators(digits: string): string {
  let result = "";
  let i = digits.length;
  const start = digits.startsWith("-") ? 1 : 0;
  for (; i >= start + 4; i -= 3) {
    result = `_${digits.slice(i - 3, i)}${result}`;
  }
  return i === digits.length ? digits : `${digits.slice(0, i)}${result}`;
}

/** The same, from the left, for the fractional part. */
function addSeparatorsAfterPoint(digits: string): string {
  let result = "";
  let i = 0;
  for (; i < digits.length - 3; i += 3) {
    result += `${digits.slice(i, i + 3)}_`;
  }
  return i === 0 ? digits : `${result}${digits.slice(i)}`;
}

/** A bigint, with digit groups under `numericSeparator`. */
export function formatBigInt(value: bigint, numericSeparator = false): string {
  const digits = String(value);
  return `${numericSeparator ? addSeparators(digits) : digits}n`;
}

export function formatNumber(value: number, numericSeparator = false): string {
  // Numeric grouping does not erase the sign bit of zero.
  if (Object.is(value, -0)) return "-0";
  if (!numericSeparator) {
    return String(value);
  }
  const asString = String(value);
  const integer = Math.trunc(value);
  if (integer === value) {
    // Exponential notation has no digit groups to insert into.
    if (!Number.isFinite(value) || asString.includes("e")) {
      return asString;
    }
    return addSeparators(asString);
  }
  if (Number.isNaN(value) || asString.includes("e")) {
    return asString;
  }
  const decimal = asString.indexOf(".");
  return `${addSeparators(asString.slice(0, decimal))}.${
    addSeparatorsAfterPoint(asString.slice(decimal + 1))
  }`;
}

/** A property name as Node's inspect recognises it. */
export function isBareInspectKey(key: string): boolean {
  if (key.length === 0) return false;
  for (let at = 0; at < key.length; at++) {
    const code = key.charCodeAt(at);
    if (code === 95 || (code >= 65 && code <= 90) || (code >= 97 && code <= 122)) continue;
    if (at === 0 || code < 48 || code > 57) return false;
  }
  return true;
}

/** Split after each newline, without manufacturing an empty trailing row. */
function stringLines(value: string): string[] {
  let lineCount = 1;
  let newline = value.indexOf("\n");
  while (newline !== -1 && newline + 1 < value.length) {
    lineCount += 1;
    newline = value.indexOf("\n", newline + 1);
  }

  const lines = new Array<string>(lineCount);
  let start = 0;
  for (let index = 0; index < lineCount - 1; index++) {
    const end = value.indexOf("\n", start) + 1;
    lines[index] = value.slice(start, end);
    start = end;
  }
  lines[lineCount - 1] = value.slice(start);
  return lines;
}

export function formatInspectedString(
  original: string,
  maxStringLength: number,
  breakLength: number,
  indentation: number,
  stylize: Stylize,
): string {
  let value = original;
  let trailer = "";
  if (value.length > maxStringLength) {
    const remaining = value.length - maxStringLength;
    value = value.slice(0, maxStringLength);
    trailer = `... ${remaining} more character${remaining === 1 ? "" : "s"}`;
  }

  if (
    value.length > 16 &&
    value.length > breakLength - indentation - 4
  ) {
    const lines = stringLines(value);
    const formatted = new Array<string>(lines.length);
    for (let index = 0; index < lines.length; index++) {
      const line = lines[index];
      if (line === undefined) {
        throw new Error(`inspected string is missing line ${index}`);
      }
      formatted[index] = stylize(quoteString(line), "string");
    }
    return `${formatted.join(` +\n${" ".repeat(indentation + 2)}`)}${trailer}`;
  }

  return `${stylize(quoteString(value), "string")}${trailer}`;
}

export function inspectCollectionLabel(kind: string, size: number): string {
  return `${kind}(${size})`;
}

export function inspectEmptyCollection(kind: string): string {
  return `${inspectCollectionLabel(kind, 0)} {}`;
}

export function inspectMapEntry(key: string, value: string): string {
  return `${key} => ${value}`;
}

export function inspectRemaining(count: number): string {
  return `... ${count} more item${count === 1 ? "" : "s"}`;
}

/** The name and message that Node puts before an error's stack frames. */
export function inspectErrorHeader(constructor: string, name: string, message: string): string {
  const label = constructor !== name && name.endsWith("Error")
    ? constructor.includes(name) ? constructor : `${constructor} [${name}]`
    : name;
  return label === "" ? message : message === "" ? label : `${label}: ${message}`;
}
