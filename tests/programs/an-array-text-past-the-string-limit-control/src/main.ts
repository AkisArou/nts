// The control of `an-array-text-past-the-string-limit`: the same shapes, each
// part three units long, so every text fits and prints.

function describe(error: unknown): string {
  return error instanceof RangeError ? error.message : "unexpected exception";
}

/** The part every shape repeats: three units, where the fixture's is half the
 * limit. */
function small(): string {
  return "x".repeat(3);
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

/** Two parts and a separator. */
export function twoHalves(): string {
  const part = small();
  const parts: unknown[] = [part, part];
  try {
    return String(String(parts).length);
  } catch (error) {
    return describe(error);
  }
}

/** Seventeen parts. */
export function seventeenHalves(): string {
  const part = small();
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

/** Arrays of arrays. */
export function nestedHalves(): string {
  const part = small();
  const parts: string[][] = [[part], [part]];
  try {
    return String(`${parts}`.length);
  } catch (error) {
    return describe(error);
  }
}

/** A number between the parts. */
export function mixedParts(): string {
  const part = small();
  const parts: (string | number)[] = [part, 7, part];
  try {
    return String(("" + parts).length);
  } catch (error) {
    return describe(error);
  }
}

/** Every element is printed. */
export function noLaterElementPrinted(): string {
  const part = small();
  const events: string[] = [];
  const parts: unknown[] = [part, part, new Later(events)];
  try {
    return String(String(parts).length) + ":" + events.join(",");
  } catch (error) {
    return describe(error) + ":" + events.join(",");
  }
}

/** One element: its text is the array's. */
export function oneHalf(): string {
  const part = small();
  const parts: unknown[] = [part];
  return String(String(parts).length);
}

/** One number: its text is built. */
export function oneNumber(): string {
  const parts: unknown[] = [7.5];
  return String(parts);
}

/** One array of two parts. */
export function oneNestedPair(): string {
  const part = small();
  const parts: string[][] = [[part, part]];
  try {
    return String(String(parts).length);
  } catch (error) {
    return describe(error);
  }
}
