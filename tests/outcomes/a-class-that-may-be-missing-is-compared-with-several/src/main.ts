// run: check
//
// A class that may be missing is compared with the classes it can be, and an
// absence is none of them: a `?.` skips the whole chain, and a store throws
// after its value. Both were refused by name. The control names the class. An
// outcome because the JVM declines storing the constructor in the slots of the
// union's layout (NTS4001, #867).

let log = "";
function note(n: number): number {
  log += "v" + n;
  return n + 1;
}
function attempt(run: () => unknown): string {
  log = "";
  try {
    return String(run()) + "|" + log;
  } catch (error) {
    return (error as Error).name + ": " + (error as Error).message + "|" + log;
  }
}

class Tray {
  static level = 1;
  static kind(n = 0): string {
    return "tray" + n;
  }
  static self(): typeof Tray {
    return this;
  }
}
class Crate extends Tray {
  static override level = 2;
  static override kind(n = 0): string {
    return "crate-" + n;
  }
}
function maybe(n: number): typeof Tray | undefined {
  log += "m";
  return n > 3 ? Crate : n > 1 ? Tray : undefined;
}

export function chained(n: number): string {
  return attempt(() => maybe(n)?.kind(note(n))) + attempt(() => maybe(n)?.level);
}
export function longer(n: number): string {
  return attempt(() => maybe(n)?.kind(note(1)).length) + attempt(() => maybe(n)?.self()?.kind(4).length);
}
export function stored(n: number): string {
  Tray.level = 1;
  Crate.level = 2;
  return attempt(() => (maybe(n)!.level = note(n))) + Tray.level + "," + Crate.level;
}
export function readFirst(n: number): string {
  Tray.level = 1;
  Crate.level = 2;
  return attempt(() => (maybe(n)!.level += note(n))) + Tray.level + "," + Crate.level;
}
export function control(n: number): string {
  return attempt(() => Crate.kind(note(n)).length) + attempt(() => (Crate.level = note(n)));
}
