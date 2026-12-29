// The least bigint 128 bits hold. Its digits alone are one more than the
// greatest, so a literal read before its minus sign was refused (NTS1001) while
// the number it spells fits.

const LEAST = -170141183460469231731687303715884105728n;

export function written(n: number): string {
  const least = -170141183460469231731687303715884105728n;
  return `${least} ${least + BigInt(n & 7)}`;
}

export function inAnotherBase(n: number): string {
  const hex = -0x80000000000000000000000000000000n;
  const grouped = -(170_141_183_460_469_231_731_687_303_715_884_105_728n);
  return `${hex === LEAST} ${grouped === LEAST} ${n}`;
}

export function atModuleScope(n: number): string {
  return `${LEAST} ${LEAST < -5n} ${LEAST / -2n} ${n}`;
}

// Every other negated literal is the value it was.
export function others(n: number): string {
  return `${-0n} ${-1n} ${-9223372036854775809n} ${- -7n} ${BigInt(n & 7) * -3n}`;
}

// `~` was lowered as a number's, which is invalid HIR on a bigint. Programs
// that spell the least value reach it once the literal compiles.
export function complements(n: number): string {
  return `${~18446744073709551621n} ${~-7n} ${~LEAST} ${~(LEAST + BigInt(n & 7))}`;
}
