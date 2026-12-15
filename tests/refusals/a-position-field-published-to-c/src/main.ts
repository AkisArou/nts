// expect: emit-c -> emits-c nts_units_char_code_at
//
// Kept as a guard.
//
// Exporting Scanner publishes its layout in `program.h` even with plain
// `emit-c`. A C caller can write any value to `at`, including a negative index
// that passes the loop's `at < length` test.
//
// The scan must keep its bounds check with either reader. A direct read uses
// `nts_str_char_code_at`, and the units view uses `nts_units_char_code_at`.
// Both return NaN for an out-of-range index before reading a unit. The loop
// currently uses the units view.
//
// The non-exported controls `a-position-field-only-ever-increased` and
// `a-position-field-decreased-behind-a-guard` emit the unchecked `nts_unit`
// because their field stores prove the scan index stays in range.
export class Scanner {
  readonly source: string;
  at = 0;

  constructor(source: string) {
    this.source = source;
  }

  scan(): number {
    const source = this.source;
    const length = source.length;
    let at = this.at;
    while (at < length) {
      if (source.charCodeAt(at) === 34) break;
      at++;
    }
    this.at = at;
    return at;
  }
}

export function run(text: string): number {
  return new Scanner(text).scan();
}
