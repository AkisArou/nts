// A function's string-length guards with no `catch`, `finally` or iterator
// between them and its exit throw from one block, and a guard under a
// `finally` keeps an arm of its own. Each case's control is the same call
// with three-unit operands, which no guard refuses.

// node:buffer.constants.MAX_STRING_LENGTH on the 64-bit Node oracle.
const limit = 536870888;

function describe(error: unknown): string {
  return error instanceof RangeError ? error.message : "unexpected exception";
}

let largePart = "";

/** Two of these cross the limit by four units. */
function halfPlusTwo(): string {
  if (largePart.length === 0) {
    const quarter = "x".repeat((limit + 4) / 4);
    largePart = quarter + quarter;
  }
  return largePart;
}

function operand(over: boolean): string {
  return over ? halfPlusTwo() : "xyz";
}

let effects = "";

/** Two frame-free guards: `which` says which of them is handed both parts. */
function twoGuards(left: string, right: string, which: number): number {
  const first = left + (which === 1 ? right : "a");
  effects += "first;";
  const second = (which === 2 ? right : "b") + left;
  effects += "second;";
  return first.length + second.length;
}

export function firstGuardRefuses(over: boolean): string {
  effects = "";
  try {
    return `${twoGuards(operand(over), operand(over), 1)}:${effects}`;
  } catch (error) {
    return `${describe(error)}:${effects}`;
  }
}

export function secondGuardRefuses(over: boolean): string {
  effects = "";
  try {
    return `${twoGuards(operand(over), operand(over), 2)}:${effects}`;
  } catch (error) {
    return `${describe(error)}:${effects}`;
  }
}

/** A frame-free guard, then one under a `finally`, in one function. */
function guardUnderFinally(left: string, right: string): number {
  const outside = left + "c";
  effects += "outside;";
  try {
    return (outside + right).length;
  } finally {
    effects += "finally;";
  }
}

export function refusedUnderFinally(over: boolean): string {
  effects = "";
  try {
    return `${guardUnderFinally(operand(over), operand(over))}:${effects}`;
  } catch (error) {
    return `${describe(error)}:${effects}`;
  }
}
