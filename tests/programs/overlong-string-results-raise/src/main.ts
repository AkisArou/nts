// expect-ir: c llvm: count str.concat.parts in fusedGetterOrder == 1

// Every over-limit case here fails its length check before it allocates the
// result. The one large value is a shared operand two of which cross the
// limit (256 MiB narrow), built once, and only the concat-family cases use it;
// each case's control has the same shape with a three-unit operand. The
// exact-limit successes need a 512 MiB result and run in a separately admitted
// proof, not here.

// node:buffer.constants.MAX_STRING_LENGTH on the 64-bit Node oracle.
const limit = 536870888;

function describe(error: unknown): string {
  return error instanceof RangeError ? error.message : "unexpected exception";
}

function units(length: number): string {
  return "x".repeat(length);
}

let largePart = "";

/** Two of these cross the limit by four units. */
function halfPlusTwo(): string {
  if (largePart.length === 0) {
    // One concat of one shared quarter allocates the result once on every
    // backend, where a repeat this long holds a second copy on the JVM.
    const quarter = units((limit + 4) / 4);
    largePart = quarter + quarter;
  }
  return largePart;
}

export function repeat(over: boolean): string {
  try {
    return "xy".repeat(over ? 1e30 : 3);
  } catch (error) {
    return describe(error);
  }
}

export function repeatOneOver(over: boolean): string {
  try {
    return "x".repeat(over ? limit + 1 : 3);
  } catch (error) {
    return describe(error);
  }
}

export function padStart(over: boolean): string {
  try {
    return "xy".padStart(over ? Infinity : 5, "z");
  } catch (error) {
    return describe(error);
  }
}

export function padEnd(over: boolean): string {
  try {
    return "xy".padEnd(over ? limit + 1 : 5, "z");
  } catch (error) {
    return describe(error);
  }
}

export function join(over: boolean): string {
  // Eight references and one more unit cross the limit by one.
  const part = units(over ? limit / 8 : 3);
  const parts: string[] = [part, part, part, part, part, part, part, part, "z"];
  try {
    return String(parts.join("").length);
  } catch (error) {
    return describe(error);
  }
}

function concatPair(left: string, right: string): number {
  return (left + right).length;
}

/** The RangeError crosses a call boundary to the caller's catch. */
export function concat(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  try {
    return String(concatPair(part, part));
  } catch (error) {
    return describe(error);
  }
}

class Operands {
  readonly part: string;
  readonly events: string[];

  constructor(part: string, events: string[]) {
    this.part = part;
    this.events = events;
  }

  get first(): string {
    this.events.push("first");
    return this.part;
  }

  get later(): string {
    this.events.push("later");
    return this.part;
  }
}

/** The chain overflows at its second operand, before the later getter runs. */
export function fusedGetterOrder(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  const events: string[] = [];
  const operands = new Operands(part, events);
  try {
    const result = part + operands.first + operands.later + part + part + part + part + part + part;
    events.push(String(result.length));
  } catch (error) {
    events.push(describe(error));
  }
  return events.join(",");
}

/** The failed append leaves the previous value in place. */
export function appendInLoop(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  let result = part;
  try {
    for (let i = 0; i < 2; i++) {
      result += part;
    }
    return String(result.length);
  } catch (error) {
    return describe(error) + ":" + result.length;
  }
}

/** A refused append leaves the string it was handed as it was. */
export function appendOnce(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  let s = part;
  try {
    s += part;
    return String(s.length);
  } catch (error) {
    return String(s.length) + " " + String(error instanceof RangeError);
  }
}

/** The same with nothing reading the string after the throw: the append
 * consumes it, and gives it back when it refuses. */
export function appendOnceUnread(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  let s = part + "!";
  try {
    s += part;
    return String(s.length);
  } catch (error) {
    return String(error instanceof RangeError);
  }
}

/**
 * Builds nothing anyone can see but its string, so its string can be built
 * onto the caller's (`hir::destinations`), and a refusal there is the
 * caller's throw.
 */
/**
 * The same pieces with no effect: called only to be appended, it appends onto
 * the caller's string (`hir::destinations`), and its refusal there is the
 * same `RangeError` node throws at its own second append.
 */
function pieces(part: string): string {
  let out = "<";
  out += part;
  out += part;
  return out;
}

/** A callee with no effect crosses at its second part. */
export function intoTransparentCallee(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  let result = "[";
  try {
    result += pieces(part);
    return String(result.length);
  } catch (error) {
    return describe(error);
  }
}

/**
 * Builds its own string onto a literal; called only to be appended, so under
 * counting the caller's string is passed in and this appends onto it
 * (`hir::destinations`). Its own string crosses the limit at the second
 * append, which throws here, before the log.
 */
function ownPieces(part: string, events: string[]): string {
  let out = "<";
  out += part;
  out += part;
  events.push("built");
  return out;
}

/** The callee's own string crosses; the handler reads the caller's string. */
export function intoCalleeCrosses(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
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

/** The same, with nothing reading the caller's string after the throw. */
export function intoCalleeCrossesUnread(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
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
