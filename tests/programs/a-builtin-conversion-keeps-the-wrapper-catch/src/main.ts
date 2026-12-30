// A local conversion failure must propagate through the compiled wrapper.
// Each control changes only the converted value (or its valueOf body).
const key = Symbol("conversion");
class ThrowingValue { valueOf(): number { throw 3; } }
class PlainValue { valueOf(): number { return -3; } }

function nanSubjectTarget(): number { return +isNaN(1n as any); }
export function nanSubject(n: number): number {
  try { return nanSubjectTarget() + n; } catch { return 91; }
}
function nanControlTarget(): number { return +isNaN(1 as any); }
export function nanControl(n: number): number {
  try { return nanControlTarget() + n; } catch { return 91; }
}
function finiteSubjectTarget(): number { return +isFinite(1n as any); }
export function finiteSubject(n: number): number {
  try { return finiteSubjectTarget() + n; } catch { return 91; }
}
function finiteControlTarget(): number { return +isFinite(1 as any); }
export function finiteControl(n: number): number {
  try { return finiteControlTarget() + n; } catch { return 91; }
}
function mathSubjectTarget(): number { return Math.abs(1n as any); }
export function mathSubject(n: number): number {
  try { return mathSubjectTarget() + n; } catch { return 91; }
}
function mathControlTarget(): number { return Math.abs(1 as any); }
export function mathControl(n: number): number {
  try { return mathControlTarget() + n; } catch { return 91; }
}
function parseIntSubjectTarget(): number { return parseInt(key as any); }
export function parseIntSubject(n: number): number {
  try { return parseIntSubjectTarget() + n; } catch { return 91; }
}
function parseIntControlTarget(): number { return parseInt('17' as any); }
export function parseIntControl(n: number): number {
  try { return parseIntControlTarget() + n; } catch { return 91; }
}
function parseFloatSubjectTarget(): number { return parseFloat(key as any); }
export function parseFloatSubject(n: number): number {
  try { return parseFloatSubjectTarget() + n; } catch { return 91; }
}
function parseFloatControlTarget(): number { return parseFloat('17' as any); }
export function parseFloatControl(n: number): number {
  try { return parseFloatControlTarget() + n; } catch { return 91; }
}
function objectSubjectTarget(): number { return Math.abs(new ThrowingValue() as any); }
export function objectSubject(n: number): number {
  try { return objectSubjectTarget() + n; } catch { return 91; }
}
function objectControlTarget(): number { return Math.abs(new PlainValue() as any); }
export function objectControl(n: number): number {
  try { return objectControlTarget() + n; } catch { return 91; }
}

// The same object must use the conversion hint selected by each builtin.
class HintValue {
  valueOf(): number { throw 3; }
  toString(): string { return "17"; }
}
function numberHintTarget(): number { return Math.abs(new HintValue() as any); }
export function numberHint(n: number): number {
  try { return numberHintTarget() + n; } catch { return 91; }
}
function parseIntHintTarget(): number { return parseInt(new HintValue() as any); }
export function parseIntHint(n: number): number {
  try { return parseIntHintTarget() + n; } catch { return 91; }
}
function parseFloatHintTarget(): number { return parseFloat(new HintValue() as any); }
export function parseFloatHint(n: number): number {
  try { return parseFloatHintTarget() + n; } catch { return 91; }
}
function encodeURIHintTarget(): number { return encodeURI(new HintValue() as any).length; }
export function encodeURIHint(n: number): number {
  try { return encodeURIHintTarget() + n; } catch { return 91; }
}
function encodeURIComponentHintTarget(): number { return encodeURIComponent(new HintValue() as any).length; }
export function encodeURIComponentHint(n: number): number {
  try { return encodeURIComponentHintTarget() + n; } catch { return 91; }
}
function decodeURIHintTarget(): number { return decodeURI(new HintValue() as any).length; }
export function decodeURIHint(n: number): number {
  try { return decodeURIHintTarget() + n; } catch { return 91; }
}
function decodeURIComponentHintTarget(): number { return decodeURIComponent(new HintValue() as any).length; }
export function decodeURIComponentHint(n: number): number {
  try { return decodeURIComponentHintTarget() + n; } catch { return 91; }
}

// A nullable object converts its absence before any valueOf call.
function nullableNullTarget(n: number): number {
  const value: PlainValue | null = n < 0 ? null : new PlainValue();
  return Math.abs(value as any);
}
function nullableNullNormalized(n: number): number {
  const value: PlainValue | null = n < 0 ? null : new PlainValue();
  if (value === null) return 0;
  return Math.abs(value as any);
}
export function nullableNullSubject(n: number): number {
  try { return nullableNullTarget(n); } catch { return 91; }
}
export function nullableNullControl(n: number): number {
  try { return nullableNullNormalized(n); } catch { return 91; }
}
function nullableUndefinedTarget(n: number): number {
  const value: PlainValue | undefined = n < 0 ? undefined : new PlainValue();
  return Math.abs(value as any);
}
function nullableUndefinedNormalized(n: number): number {
  const value: PlainValue | undefined = n < 0 ? undefined : new PlainValue();
  if (value === undefined) return NaN;
  return Math.abs(value as any);
}
export function nullableUndefinedSubject(n: number): number {
  try { return nullableUndefinedTarget(n); } catch { return 91; }
}
export function nullableUndefinedControl(n: number): number {
  try { return nullableUndefinedNormalized(n); } catch { return 91; }
}
