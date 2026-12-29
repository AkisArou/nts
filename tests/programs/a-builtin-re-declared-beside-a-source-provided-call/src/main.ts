// A module re-declares a builtin with a type of its own, beside a builtin call
// that a source provider supplies (`Date.UTC`). Choosing that provider looks up
// only the names a source provider can supply, so the re-declaration stays the
// program's: `suppressedOf` is refused by name, as it is without the provider
// (`an ambient re-declaration of builtin `SuppressedError` with a different
// type`), and `firstDay` compiles. Looking up every name stopped the whole
// build at the re-declaration, as it stopped runtime/node's stream module. The
// control has no re-declaration.

interface OwnSuppressed {
  readonly error: unknown;
  readonly suppressed: unknown;
}

interface OwnSuppressedConstructor {
  new (error: unknown, suppressed: unknown, message?: string): OwnSuppressed;
}

declare const SuppressedError: OwnSuppressedConstructor;

export function firstDay(year: number): number {
  return new Date(Date.UTC(year, 0, 1)).getUTCDay();
}

export function suppressedOf(error: string, suppressed: string): string {
  return String(new SuppressedError(error, suppressed).suppressed);
}
