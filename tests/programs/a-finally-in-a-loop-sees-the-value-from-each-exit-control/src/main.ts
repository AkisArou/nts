// The same calls and loop with the finally block removed.

class Piece {
  readonly value: number;
  constructor(value: number) {
    this.value = value;
  }
  read(fail: boolean): number {
    if (fail) throw new Error("read");
    return this.value;
  }
}

function pick(value: number): Piece {
  if (value < 0) throw new Error("pick");
  return new Piece(value);
}

class Cleanup {
  count = 0;
}

function trace(scenario: number, cleanup: Cleanup): string {
  let s = "";
  for (let i = 0; i < 3; i++) {
    // Each scenario takes effect after the first ordinary iteration.
    const action = i === 1 ? scenario : 0;
    try {
      try {
        // 1–4 leave the try by break, continue, return or a method throw.
        const fails = (action >= 4 && action <= 8) || action === 14;
        s += pick(action === 13 ? -1 : i).read(fails);
        if (action === 1) break;
        if (action === 2) continue;
        if (action === 3 || action === 9 || action === 12) return s + "t";
      } catch (error) {
        // 5–8 leave the catch in the same four ways.
        s += (error as Error).message;
        s += pick(action === 14 ? -1 : i).read(action === 8);
        if (action === 5) break;
        if (action === 6) continue;
        if (action === 7) return s + "c";
      }
    } catch (error) {
      s += "!" + (error as Error).message;
    }
    s += ".";
  }
  return s;
}

export function throughFinally(): string {
  let results = "";
  // Include normal completion and the three factory throws (13–15).
  for (let scenario = 0; scenario < 16; scenario++) {
    const cleanup = new Cleanup();
    const result = trace(scenario, cleanup);
    results += result + ":" + cleanup.count + ";";
  }
  return results;
}
