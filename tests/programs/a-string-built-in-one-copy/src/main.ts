// expect-ir: c llvm: count str.concat.parts in getterChain == 2
// expect-ir: c llvm: count str.concat.parts in getterTemplate == 2
// expect-ir: c llvm: count str.concat.parts in primitiveOrder == 1
// expect-ir: c llvm: count str.concat.parts in templateConversionOrder == 1
// expect-ir: c llvm: count str.concat.parts in charCodeAndSlice == 1
// expect-ir: c llvm: no concat in charCodeAndSlice
// expect-ir: c llvm: count str.concat.parts in arithmetic == 1
// expect-ir: c llvm: count str.fragment in arithmetic == 2
// expect-ir: c llvm: no concat in arithmetic
// expect-ir: c llvm: count str.concat.parts in storedConversion == 1
// expect-ir: c llvm: no str.fragment in storedConversion
// expect-ir: c llvm: count call.extern(nts_number_to_string) in storedConversion == 1

// Every export returns the whole trace or the whole string. The shape proof
// separately checks that the fresh concatenations have one final allocation.
let trace = 0;
let saved = "";

class Parts {
  constructor(readonly n: number) {}

  get first(): string {
    trace = trace * 10 + 1;
    return "a";
  }

  get middle(): number {
    trace = trace * 10 + 2;
    if ((this.n & 1) !== 0) throw new Error("middle");
    return this.n;
  }

  get last(): string {
    trace = trace * 10 + 3;
    return "Ω";
  }
}

export function getterChain(n: number): string {
  const parts = new Parts(n);
  trace = 0;
  try {
    const result = parts.first + parts.middle + parts.last;
    return trace + "/" + result;
  } catch {
    return "caught/" + trace;
  }
}

export function getterTemplate(n: number): string {
  const parts = new Parts(n);
  trace = 0;
  try {
    const result = `${parts.first}/${parts.middle}/${parts.last}`;
    return trace + "/" + result;
  } catch {
    return "caught/" + trace;
  }
}

class Observable {
  constructor(readonly n: number) {}

  valueOf(): number {
    trace = trace * 10 + 4;
    return this.n;
  }

  toString(): string {
    trace = trace * 10 + 5;
    return "text";
  }
}

export function primitiveOrder(n: number): string {
  const parts = new Parts(n);
  trace = 0;
  const result = new Observable(n) + parts.first + parts.last;
  return trace + "/" + result;
}

export function templateConversionOrder(n: number): string {
  const parts = new Parts(n);
  trace = 0;
  const result = `${parts.first}${new Observable(n)}${parts.last}`;
  return trace + "/" + result;
}

export function arithmetic(a: number, b: number): string {
  return a + b + "/" + (b + b) + "/end";
}

export function aliasedSlice(n: number): string {
  const base = (n & 1 ? "Ω" : "abc") + "0123456789".repeat(12) + "\ud800";
  const alias = base.slice(2, 100);
  const empty = base.slice(2, 2);
  return base + alias + empty + base + "\udc00";
}

export function storedConversion(n: number): string {
  const text = String(n);
  saved = text;
  return "[" + text + "]";
}

export function readStoredConversion(n: number): string {
  return storedConversion(n) + "/" + saved;
}

export function primitiveWidths(n: number): string {
  return `${(n & 1) !== 0}:${BigInt(n | 0)}:${n}:${String.fromCharCode(0xd800 | (n & 15))}`;
}

export function charCodeAndSlice(text: string, n: number): string {
  return text + text.slice(1, 21) + String.fromCharCode(n | 0);
}

export function rhsAccumulation(a: string, b: string, c: string, n: number): string {
  let out = "";
  for (let i = 0; i < (n & 3); i++) {
    out += a + b + c;
  }
  return out;
}

export function leftSpineAccumulation(a: string, b: string, c: string, n: number): string {
  let out = "";
  for (let i = 0; i < (n & 3); i++) {
    out = out + a + b + c;
  }
  return out;
}
