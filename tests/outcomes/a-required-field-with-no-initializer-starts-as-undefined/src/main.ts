// run: check
// A constructor that hands the object on before it writes a field shows it
// `undefined`, whatever the field's type says, and so does a field that is only
// `declare`d. Both reads currently answer false instead of true. The
// initialized control must continue to agree. A field marked `value!: number`
// is tests/programs/a-field-read-before-it-is-written.
class Ready { value: number; constructor(n: number) { this.value = n; } }
class BeforeWrite {
  padding = 17;
  seen: boolean;
  value: number;
  constructor(n: number) {
    this.seen = readBeforeWrite(this);
    this.value = n;
  }
}

function readBeforeWrite(value: BeforeWrite): boolean {
  return value.value === undefined;
}

export function initialized(n: number): number {
  return new Ready(n).value;
}

export function duringConstructor(n: number): boolean {
  return new BeforeWrite(n).seen;
}

class Declared {
  padding = 17;
  declare value: number;
}

export function onlyDeclared(n: number): string {
  const made = new Declared();
  const before = made.value === undefined;
  made.value = n;
  return `${before} ${made.value}`;
}
