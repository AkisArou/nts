// expect: an ambient re-declaration of builtin `Date` with a different type
//
// A builtin that a source provider supplies (`Date.UTC`), re-declared by the
// module with a type of its own. Choosing a source provider looks up `Date`,
// meets the conflicting declaration and stops by name: the call is never bound
// to the provider's `UTC`, which returns a number where this one says a string.
// The guard for `a-builtin-re-declared-beside-a-source-provided-call`, whose
// re-declared builtin has no source provider and so is never looked up.

interface OwnDateConstructor {
  UTC(year: number, month: number, day: number): string;
}

declare const Date: OwnDateConstructor;

export function utcText(year: number): string {
  return Date.UTC(year, 0, 1);
}
