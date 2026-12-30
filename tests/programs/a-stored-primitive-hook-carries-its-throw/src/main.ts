function maybeFail(n: number): number {
  if (n > 0) throw 14;
  return n;
}

export function throughLiteralMethod(n: number): number {
  const hook = { valueOf(): number { return maybeFail(n); } };
  const value: any = hook;
  try { return +value; }
  catch (error) { return error as number; }
}

export function throughLiteralMethodControl(n: number): number {
  return n > 0 ? 14 : n;
}

class ErasedHook {
  toString: any = () => "own";
  valueOf(): number { return 7; }
}

function erasedHookText(value: any): string { return String(value); }

export function erasedOwnHook(n: number): string {
  const value = new ErasedHook();
  const before = erasedHookText(value);
  value.toString = n > 0 ? (() => "current") : 0;
  return before + ":" + erasedHookText(value);
}

export function erasedOwnHookControl(n: number): string {
  return "own:" + (n > 0 ? "current" : "7");
}
