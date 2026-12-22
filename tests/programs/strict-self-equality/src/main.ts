// expect-ir: all: no eq in objectIdentity
// expect-ir: all: count eq in numberIdentity == 2
// expect-ir: all: count ne in numberIdentity == 1
// expect-ir: all: count eq in erasedIdentity == 1
// expect-ir: all: count ne in erasedIdentity == 1
// expect-ir: all: count eq in optionalIdentity == 1
// expect-ir: all: count ne in optionalIdentity == 1

export function objectIdentity(input: number): boolean {
  const value = { input };
  return value === value;
}

// Zero produces NaN at runtime. Other finite, nonzero inputs produce 1.
export function numberIdentity(input: number): string {
  const value = input / input;
  return `${value === value}/${value !== value}/${value == value}`;
}

export function erasedIdentity(input: number, asNumber: boolean): string {
  const value: unknown = asNumber ? input / input : "text";
  return `${value === value}/${value !== value}`;
}

export function optionalIdentity(input: number, present: boolean): string {
  const value: number | undefined = present ? input / input : undefined;
  return `${value === value}/${value !== value}`;
}
