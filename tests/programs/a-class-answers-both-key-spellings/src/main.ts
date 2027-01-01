class Settings {
  static limit = 10;
  static flavor = 1;
  static helper(): number { return this.flavor; }
  own = 1;
}
class Strict extends Settings {
  static override flavor = 2;
  static mine = 2;
}

export function written(n: number): string {
  return [
    Object.hasOwn(Settings, "limit"), Object.hasOwn(Settings, "helper"),
    Object.hasOwn(Settings, "nope"), Object.hasOwn(Settings, "name"),
    Object.hasOwn(Settings, "prototype"), Object.hasOwn(Strict, "limit"),
    Object.hasOwn(Strict, "mine"), "limit" in Strict, "nope" in Strict,
    Object.hasOwn(Strict, "helper@Settings"), "helper@Settings" in Strict, Strict.helper(), n,
  ].join();
}

export function computed(n: number): string {
  const answers: boolean[] = [];
  for (const key of ["limit", "helper", "nope", "name", "prototype", "mine", "helper@Settings"]) {
    answers.push(Object.hasOwn(Settings, key), Object.hasOwn(Strict, key), key in Strict);
  }
  return [answers.join(), n].join();
}

// expect-ir: all: count const in knownStatic == 1
// expect-ir: all: no eq in knownStatic
// expect-ir: all: no call in knownStatic
export function knownStatic(): boolean {
  return "limit" in Strict;
}
