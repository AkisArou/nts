// The control for the builder and printer cases the JVM declined in
// `overlong-string-results-raise`, differing from them in one thing: the shared
// large operand is an eighth of the limit, not half of it plus two, so every
// string these build is inside the limit and is built in full. Every backend
// must answer node here, and the JVM did under its old 512 MiB heap as well,
// where the fixture's cases declined: two half-limit strings beside each other
// did not fit that heap.
//
// The fixture's console line is left out: here it would write an eighth of a
// gigabyte to stderr, which is not what either fixture is about.

// node:buffer.constants.MAX_STRING_LENGTH on the 64-bit Node oracle.
const limit = 536870888;

function describe(error: unknown): string {
  return error instanceof RangeError ? error.message : "unexpected exception";
}

function units(length: number): string {
  return "x".repeat(length);
}

let largePart = "";

/** Two of these, and a few units more, stay well inside the limit. */
function eighth(): string {
  if (largePart.length === 0) {
    largePart = units((limit + 8) / 8);
  }
  return largePart;
}

function pieces(part: string): string {
  let out = "<";
  out += part;
  out += part;
  return out;
}

export function intoTransparentCallee(large: boolean): string {
  const part = large ? eighth() : units(3);
  let result = "[";
  try {
    result += pieces(part);
    return String(result.length);
  } catch (error) {
    return describe(error);
  }
}

function ownPieces(part: string, events: string[]): string {
  let out = "<";
  out += part;
  out += part;
  events.push("built");
  return out;
}

export function intoCalleeCrosses(large: boolean): string {
  const part = large ? eighth() : units(3);
  const events: string[] = [];
  let result = "[";
  try {
    result += ownPieces(part, events);
    events.push(String(result.length));
  } catch (error) {
    events.push(describe(error) + ":" + result.length);
  }
  return events.join(",");
}

export function intoCalleeCrossesUnread(large: boolean): string {
  const part = large ? eighth() : units(3);
  const events: string[] = [];
  let result = "[";
  try {
    result += ownPieces(part, events);
    events.push(String(result.length));
  } catch (error) {
    events.push(describe(error));
  }
  return events.join(",");
}

export function stringified(large: boolean): string {
  const part = large ? eighth() : units(3);
  try {
    return String(JSON.stringify([part, part]).length);
  } catch (error) {
    return describe(error);
  }
}

export function errorText(large: boolean): string {
  const part = large ? eighth() : units(3);
  const error = new Error(part);
  error.name = part;
  try {
    return String(String(error).length);
  } catch (caught) {
    return describe(caught);
  }
}

export function errorInAnArrayText(large: boolean): string {
  const part = large ? eighth() : units(3);
  const error = new Error(part);
  error.name = part;
  try {
    return String(String([error]).length);
  } catch (caught) {
    return describe(caught);
  }
}
