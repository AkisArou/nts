// expect-ir: c llvm jvm: count str.concat.parts in fusedGetterOrder == 1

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
  let s = part;
  try {
    s += part;
    return String(s.length);
  } catch (error) {
    return String(error instanceof RangeError);
  }
}

/**
 * The pieces `ownPieces` builds, with no effect: called only to be appended,
 * it appends onto the caller's string (`hir::destinations`), and its refusal
 * there is the same `RangeError` node throws at its own second append.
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
 * Builds its own string onto a literal, then logs. The log is an effect a
 * caller can see, so this keeps its own throw and is not built onto the
 * caller's string (`hir::destinations`): its string crosses the limit at the
 * second append, which throws here, before the log.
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

// A refusal carries through the string-building operations after it, and the
// program tests once, where a run of them ends (`hir::refusal_spans`). Each
// case below builds a string past the limit and goes straight on to one thing
// that ends such a run; each must throw node's `RangeError` there, before
// that thing sees the string. Under the limit each is its own control.

function outcome(error: unknown): string {
  return String(error instanceof RangeError) + " " + describe(error);
}

/** An effect: the push must not run. */
export function refusedBeforeAnEffect(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  const events: string[] = [];
  try {
    const s = part + part;
    events.push("effect");
    events.push(String(s.length));
  } catch (error) {
    events.push(outcome(error));
  }
  return events.join(",");
}

class Holder {
  value = "";
}

/** A store: the field keeps its old string. */
export function refusedBeforeAStore(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  const holder = new Holder();
  try {
    holder.value = part + part;
    return String(holder.value.length);
  } catch (error) {
    return outcome(error) + ":" + String(holder.value.length);
  }
}

function measured(s: string): number {
  return s.length;
}

/** A call argument: the callee never sees it. */
export function refusedBeforeACall(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  try {
    return String(measured(part + part));
  } catch (error) {
    return outcome(error);
  }
}

function joined(part: string): string {
  return part + part;
}

/** A return: the caller's catch takes it. */
export function refusedBeforeAReturn(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  try {
    return String(joined(part).length);
  } catch (error) {
    return outcome(error);
  }
}

/** A throw of the string itself: the RangeError is what is thrown. */
export function refusedBeforeAThrow(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  try {
    throw part + part;
  } catch (error) {
    return typeof error === "string" ? String(error.length) : outcome(error);
  }
}

/** Its length. */
export function refusedBeforeItsLength(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  try {
    return String((part + part).length);
  } catch (error) {
    return outcome(error);
  }
}

/** An index into it. */
export function refusedBeforeAnIndex(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  try {
    return String((part + part).charCodeAt(4));
  } catch (error) {
    return outcome(error);
  }
}

/** A comparison with it. */
export function refusedBeforeAComparison(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  try {
    return String(part + part === "xxxxxx");
  } catch (error) {
    return outcome(error);
  }
}

/** A switch on it. */
export function refusedBeforeASwitch(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  try {
    switch (part + part) {
      case "xxxxxx":
        return "six";
      default:
        return "other";
    }
  } catch (error) {
    return outcome(error);
  }
}

/** A key: the map stays empty. */
export function refusedBeforeAKey(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  const seen = new Map<string, number>();
  try {
    seen.set(part + part, 1);
    return String(seen.size);
  } catch (error) {
    return outcome(error) + ":" + String(seen.size);
  }
}

/** A loop whose body has an effect: the second round's push must not run. */
export function refusedInALoopWithAnEffect(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  const events: string[] = [];
  let s = part;
  try {
    for (let i = 0; i < 3; i++) {
      s += part;
      events.push(String(i));
    }
    events.push(String(s.length));
  } catch (error) {
    events.push(outcome(error) + ":" + String(s.length));
  }
  return events.join(",");
}

function discarded(part: string): void {
  const s = part + part;
}

/** The end of the function: a string nothing reads still throws. */
export function refusedAtTheEnd(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  try {
    discarded(part);
    return "built";
  } catch (error) {
    return outcome(error);
  }
}

/** A run: the first concatenation refuses, the second carries it, and the
 * one test at the length throws. */
export function refusedThroughARun(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  try {
    const s = part + part;
    const t = "<" + s + ">";
    return String(t.length);
  } catch (error) {
    return outcome(error);
  }
}

// A later test covers an earlier one only where it throws to the same handler
// with the same state. Under the limit each is its own control, and
// `refusedThroughARun` is the run whose handler sees nothing that changed.

/** A local assigned between the refusing operation and the run's end: the
 * handler sees it as it was when the operation refused. */
export function refusedBeforeAnAssignment(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  let step = 0;
  try {
    const s = part + part;
    step = 1;
    const t = s + "!";
    step = 2;
    return String(t.length);
  } catch (error) {
    return outcome(error) + ":" + String(step);
  }
}

/** The run's own string, assigned to a local the handler reads: the handler
 * sees the string from before the operation, never the refused one. */
export function refusedIntoAHandlersLocal(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  let s = "";
  try {
    s = part + part;
    s = s + "!";
    return String(s.length);
  } catch (error) {
    return outcome(error) + ":" + String(s.length);
  }
}

/** An inner handler: the operation it guards throws to it, not to the outer
 * handler that guards what the result is carried into. */
export function refusedInAnInnerTry(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  const events: string[] = [];
  try {
    let r = "";
    try {
      r = part + part;
    } catch (error) {
      events.push("inner " + outcome(error));
      r = "?";
    }
    events.push(String(("<" + r).length));
  } catch (error) {
    events.push("outer " + outcome(error));
  }
  return events.join(",");
}

/** `JSON.stringify` of two parts and seven units of punctuation: its writers
 * build the text without a test, and the call tests what they answer. */
export function stringified(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  try {
    const text = JSON.stringify([part, part]);
    return text.endsWith('"]') ? String(text.length) : "missing closing quote or bracket";
  } catch (error) {
    return describe(error);
  }
}

/** An error's text, `name: message`: its printer answers the refusal, and the
 * conversion throws. */
export function errorText(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  const error = new Error(part);
  error.name = part;
  try {
    return String(String(error).length);
  } catch (caught) {
    return describe(caught);
  }
}

/** The same text as an array's element: the runtime joins what the printer
 * answers, carries its refusal, and the conversion throws. */
export function errorInAnArrayText(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  const error = new Error(part);
  error.name = part;
  try {
    return String(String([error]).length);
  } catch (caught) {
    return describe(caught);
  }
}

/** An array's own text, which the runtime prints (`Array.prototype.toString`
 * of erased elements): two parts and a separator pass the limit, and the
 * runtime refuses before it copies, so the conversion throws. */
export function arrayText(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  const parts: unknown[] = [part, part];
  try {
    return String(String(parts).length);
  } catch (error) {
    return describe(error);
  }
}

/** A console line, which joins its arguments before it writes them. */
export function consoleLine(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  try {
    console.error("parts", part, part);
    return "written";
  } catch (error) {
    return describe(error);
  }
}

function* yieldPair(part: string): Generator<string> {
  yield part + part;
}

/** The refusal happens in the yield operand, before next can answer. */
export function refusedBeforeAYield(over: boolean): string {
  const part = over ? halfPlusTwo() : units(3);
  const generator = yieldPair(part);
  try {
    const result = generator.next();
    return result.done ? "done" : String(result.value.length);
  } catch (error) {
    return outcome(error);
  }
}
