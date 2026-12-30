export function numberOfSymbolArray(n: number): string {
  const array = [Symbol("element")];
  const value: unknown = n > 0 ? array : [n | 0];
  try { return String(Number(value)); }
  catch (error) { return error instanceof TypeError ? "symbol" : "wrong error"; }
}

export function numberOfSymbolArrayControl(n: number): string {
  return n > 0 ? "symbol" : String(Number([n | 0]));
}

export function stringOfSymbolArray(n: number): string {
  try { return String([Symbol("element")]); }
  catch (error) { return error instanceof TypeError ? "symbol" : "wrong error"; }
}

export function stringOfSymbolArrayControl(n: number): string {
  return String([String(Symbol("element"))]);
}

export function numberOfTypedSymbolArray(n: number): string {
  const values: symbol[] = [Symbol("element")];
  try { return String(Number(values)); }
  catch (error) { return error instanceof TypeError ? "symbol" : "wrong error"; }
}

export function numberOfTypedSymbolArrayControl(n: number): string {
  return String(Number([n | 0]));
}
