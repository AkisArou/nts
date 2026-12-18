// The text of an array the runtime prints (`Array.prototype.toString`, for an
// array of erased elements or of arrays), past the string limit: node throws a
// RangeError where adding a part would pass it, and prints no element after
// that. One shared part of half the limit (256 MiB narrow) is built once; two
// of them and their separator pass the limit by one unit, and seventeen sum
// past 2^32, which a 32-bit total wraps. The control
// (`an-array-text-past-the-string-limit-control`) has the same shapes with
// three-unit parts.

// node:buffer.constants.MAX_STRING_LENGTH on the 64-bit Node oracle.
const limit = 536870888;

function describe(error: unknown): string {
  return error instanceof RangeError ? error.message : "unexpected exception";
}

let shared = "";

/** Half the limit: one concat of one shared quarter, so the part is
 * allocated once on every backend. */
function half(): string {
  if (shared.length === 0) {
    const quarter = "x".repeat(limit / 4);
    shared = quarter + quarter;
  }
  return shared;
}

/** An element that records when its text is asked for. */
class Later {
  readonly events: string[];
  constructor(events: string[]) {
    this.events = events;
  }
  toString(): string {
    this.events.push("printed");
    return "y";
  }
}

/** Two halves and a separator: one unit past the limit. */
export function twoHalves(): string {
  const part = half();
  const parts: unknown[] = [part, part];
  try {
    return String(String(parts).length);
  } catch (error) {
    return describe(error);
  }
}

/** Seventeen halves: past the limit at the second, and past 2^32 in all. */
export function seventeenHalves(): string {
  const part = half();
  const parts: unknown[] = [];
  for (let at = 0; at < 17; at++) {
    parts.push(part);
  }
  try {
    return String(String(parts).length);
  } catch (error) {
    return describe(error);
  }
}

/** Arrays of arrays: each inner text fits, the outer one does not. */
export function nestedHalves(): string {
  const part = half();
  const parts: string[][] = [[part], [part]];
  try {
    return String(`${parts}`.length);
  } catch (error) {
    return describe(error);
  }
}

/** A number between the halves: past the limit at the second half. */
export function mixedParts(): string {
  const part = half();
  const parts: (string | number)[] = [part, 7, part];
  try {
    return String(("" + parts).length);
  } catch (error) {
    return describe(error);
  }
}

/** No element after the one that passes the limit is printed. */
export function noLaterElementPrinted(): string {
  const part = half();
  const events: string[] = [];
  const parts: unknown[] = [part, part, new Later(events)];
  try {
    return String(String(parts).length) + ":" + events.join(",");
  } catch (error) {
    return describe(error) + ":" + events.join(",");
  }
}

/** One element: its text is the array's, uncopied, and fits. */
export function oneHalf(): string {
  const part = half();
  const parts: unknown[] = [part];
  return String(String(parts).length);
}

/** One number: its text is built. */
export function oneNumber(): string {
  const parts: unknown[] = [7.5];
  return String(parts);
}

/** One array of two halves: the inner text passes the limit. */
export function oneNestedPair(): string {
  const part = half();
  const parts: string[][] = [[part, part]];
  try {
    return String(String(parts).length);
  } catch (error) {
    return describe(error);
  }
}
