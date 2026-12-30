class Choice {
  n: number;
  constructor(n: number) { this.n = n; }
  valueOf(): number { return this.n; }
  toString(): string { return "text"; }
}

class Fallback {
  log = 0;
  valueOf(): Fallback { this.log = 1; return this; }
  toString(): string { this.log = this.log * 10 + 2; return "7"; }
}

class Broken {
  valueOf(): Broken { return this; }
  toString(): Broken { return this; }
}

class AsSymbol {
  valueOf(): symbol { return Symbol("x"); }
  toString(): symbol { return Symbol("x"); }
}

export function distinctHints(n: number): string {
  const object = new Choice(n);
  return `${String(object)}:${object}:${Number(object)}:${new Date(object as any).getTime()}`;
}

export function distinctHintsControl(n: number): string {
  return `${String("text")}:${"text"}:${Number(n)}:${new Date(n).getTime()}`;
}

export function numericAndEquality(n: number): string {
  const object: any = n ? new Choice(n) : n;
  return `${+object}:${-object}:${object * 2}:${object < 5}:${object == n}:${object === n}`;
}

export function numericAndEqualityControl(n: number): string {
  const object = n;
  return `${+object}:${-object}:${object * 2}:${object < 5}:${object == n}:${object === n}`;
}

export function firstReturnsObject(n: number): string {
  const object: any = n < 0 ? new Fallback() : null;
  if (object === null) return "control";
  const sum = object + 1;
  return `${sum}:${(object as Fallback).log}`;
}

export function firstReturnsObjectControl(n: number): string {
  if (n >= 0) return "control";
  const object = new Fallback();
  object.valueOf();
  const sum = object.toString() + 1;
  return `${sum}:${object.log}`;
}

export function bothReturnObjects(n: number): number {
  try { return Number(new Broken()) + n; } catch { return 73; }
}

export function bothReturnObjectsControl(n: number): number {
  try { return Number(new Choice(n)) + n; } catch { return 73; }
}

export function returnedSymbol(n: number): number {
  try {
    const object: any = n ? new AsSymbol() : n;
    return +object;
  } catch { return 73; }
}

export function returnedSymbolControl(n: number): number {
  try { return +(n as any); } catch { return 73; }
}

export function computedKey(n: number): number {
  const record: Record<string, number> = { text: n, other: 4 };
  const key: any = n ? new Choice(n) : "text";
  return record[key];
}

export function computedKeyControl(n: number): number {
  const record: Record<string, number> = { text: n, other: 4 };
  return record["text"];
}

class Order {
  trace = 0;
  operand(mark: number): Order {
    this.trace = this.trace * 10 + mark;
    return this;
  }
  valueOf(): number {
    this.trace = this.trace * 10 + 3;
    return 17;
  }
}

export function comparisonOrder(n: number): number {
  const recorder = new Order();
  const result = recorder.operand(1) > recorder.operand(2);
  return recorder.trace + Number(result) + n;
}

export function comparisonOrderControl(n: number): number {
  const recorder = new Order();
  const left = recorder.operand(1);
  const right = recorder.operand(2);
  const result = left.valueOf() > right.valueOf();
  return recorder.trace + Number(result) + n;
}

class ThrowingOperand {
  recorder: Order;
  constructor(recorder: Order) { this.recorder = recorder; }
  valueOf(): number {
    this.recorder.operand(3);
    throw 87;
  }
}

export function arithmeticBeforeSymbol(n: number): number {
  const recorder = new Order();
  const operand: any = new ThrowingOperand(recorder);
  const symbol = Symbol("right");
  try {
    return operand * (recorder.operand(2) && (symbol as any));
  } catch (reason) {
    return (reason === 87 ? 100 : 200) + recorder.trace + n;
  }
}

export function arithmeticBeforeSymbolControl(n: number): number {
  const recorder = new Order();
  const operand: any = new ThrowingOperand(recorder);
  try {
    return operand * (recorder.operand(2) && 5);
  } catch (reason) {
    return (reason === 87 ? 100 : 200) + recorder.trace + n;
  }
}

export function storedHook(n: number): string {
  const object = {
    toString: 0,
    valueOf: function () { return n; },
  };
  const value: any = n ? object : n;
  return String(value);
}

export function storedHookControl(n: number): string {
  return String(n);
}

class UndefinedPosition {
  valueOf(): undefined { return undefined; }
}

export function optionalPosition(n: number): string {
  const end: any = n ? new UndefinedPosition() : undefined;
  return "abc".slice(0, end);
}

export function optionalPositionControl(n: number): string {
  const end = n ? NaN : undefined;
  return "abc".slice(0, end);
}

export function undefinedAnswer(n: number): number {
  return Number(new UndefinedPosition()) + n;
}

export function undefinedAnswerControl(n: number): number {
  return Number(undefined) + n;
}

class OptionalHookParameter {
  valueOf(value = 7): number { return value; }
}

export function implicitDefault(n: number): number {
  const erased: any = n ? new OptionalHookParameter() : n;
  return Number(new OptionalHookParameter()) + Number(erased);
}

export function implicitDefaultControl(n: number): number {
  const value = n ? 7 : n;
  return 7 + value;
}

class GetterHook {
  n: number;
  constructor(n: number) { this.n = n; }
  get valueOf(): () => number { return () => this.n; }
}

export function getterConversion(n: number): number {
  const value: any = n ? new GetterHook(n) : n;
  return Number(value);
}

export function getterConversionControl(n: number): number {
  return Number(n);
}

class LiteralKey {
  trace = 0;
  toString(): string { this.trace = this.trace * 10 + 1; return "text"; }
  initializer(): number { this.trace = this.trace * 10 + 2; return 3; }
}

export function computedLiteral(n: number): number {
  const key = new LiteralKey();
  const record: Record<string, number> = { [key as any]: key.initializer() };
  return n + key.trace * 10 + record.text;
}

export function computedLiteralControl(n: number): number {
  const key = new LiteralKey();
  const name = key.toString();
  const record: Record<string, number> = { [name]: key.initializer() };
  return n + key.trace * 10 + record.text;
}

export function numberWidth(n: number): string {
  const digits = {
    valueOf(): number {
      if (n > 0) throw new RangeError("digits");
      return 2;
    },
  };
  try { return n.toFixed(digits as any); }
  catch (error) { return error instanceof RangeError ? error.message : "wrong"; }
}

export function numberWidthControl(n: number): string {
  const digits = {
    valueOf(): number {
      if (n > 0) throw new RangeError("digits");
      return 2;
    },
  };
  try { return n.toFixed(digits.valueOf()); }
  catch (error) { return error instanceof RangeError ? error.message : "wrong"; }
}

class NarrowBigInt {
  constructor(public value: bigint) {}
  valueOf(): bigint { return this.value; }
}

export function narrowBigInt(n: number): bigint {
  const integer = BigInt(n | 0);
  const value: any = n > 0 ? new NarrowBigInt(integer) : integer;
  return BigInt.asIntN(8, value);
}

export function narrowBigIntControl(n: number): bigint {
  const integer = BigInt(n | 0);
  const wrapper = new NarrowBigInt(integer);
  return BigInt.asIntN(8, n > 0 ? wrapper.valueOf() : integer);
}

export function stepIntoNumber(n: number): string {
  // The empty object shares storage with Broken, but uses Object.prototype.
  let value: any = n > 0 ? new Choice(n) : {};
  const before: number = value++;
  const after: number = --value;
  return `${before}:${after}:${stepNumberArgument(value)}`;
}

export function stepIntoNumberControl(n: number): string {
  let value = Number(n > 0 ? new Choice(n).valueOf() : "[object Object]");
  const before: number = value++;
  const after: number = --value;
  return `${before}:${after}:${value + 1}`;
}

function stepNumberArgument(value: any): number { return ++value; }

export function stepIntoErased(n: number): string {
  let value: any = n > 0 ? new NarrowBigInt(BigInt(n | 0)) : n;
  const before: unknown = value++;
  return `${typeof before}:${String(before)}:${String(value)}:${typeof (++value)}`;
}

export function stepIntoErasedControl(n: number): string {
  const before = n > 0 ? new NarrowBigInt(BigInt(n | 0)).valueOf() : n;
  const after = typeof before === "bigint" ? before + 1n : before + 1;
  const last = typeof after === "bigint" ? after + 1n : after + 1;
  return `${typeof before}:${String(before)}:${String(after)}:${typeof last}`;
}
export function erasedDateCopy(n: number): number {
  const date = new Date(n | 0);
  const erased: any = date;
  return new Date(erased).getTime();
}

export function erasedDateCopyControl(n: number): number {
  const date = new Date(n | 0);
  return new Date(date).getTime();
}

class InheritedPrinter extends Choice {}

export function inheritedPrinter(n: number): string {
  const value: any = n ? new InheritedPrinter(n) : n;
  return String(value) + ":" + `${value}` + ":" + Number(value);
}

export function inheritedPrinterControl(n: number): string {
  const text = n ? "text" : String(n);
  return text + ":" + text + ":" + n;
}

export function erasedTemplateSymbol(n: number): string {
  const value: any = n ? Symbol("x") : n;
  try { return `${value}`; }
  catch (error) { return error instanceof TypeError ? "symbol" : "wrong error"; }
}

export function erasedTemplateSymbolControl(n: number): string {
  return n ? "symbol" : String(n);
}

export function nullableDate(n: number): number {
  const value: Date | null = n > 0 ? new Date(n | 0) : null;
  return Number(value);
}

export function nullableDateControl(n: number): number {
  return Number(n > 0 ? n | 0 : null);
}

export function claimedStringSearch(n: number): boolean {
  const values = new Map<string, string>();
  const wide: Map<string, unknown> = values;
  wide.set("a", n > 0 ? new Choice(7) : "none");
  for (const value of values.values()) return "text".includes(value);
  return false;
}

export function claimedStringSearchControl(n: number): boolean {
  const values = new Map<string, string>();
  const wide: Map<string, unknown> = values;
  wide.set("a", n > 0 ? "text" : "none");
  for (const value of values.values()) return "text".includes(value);
  return false;
}

export function claimedMath(n: number): number {
  const values = new Map<string, number>();
  const wide: Map<string, unknown> = values;
  wide.set("a", n > 0 ? new Choice(-7) : 1);
  for (const value of values.values()) return Math.abs(value);
  return 0;
}

export function claimedMathControl(n: number): number {
  const values = new Map<string, number>();
  const wide: Map<string, unknown> = values;
  wide.set("a", n > 0 ? -7 : 1);
  for (const value of values.values()) return Math.abs(value);
  return 0;
}

class QuietEquality {
  field = 1;
}

function looseObjectEquality(left: QuietEquality, right: QuietEquality): boolean {
  return left == right;
}

export function quietEquality(n: number): number {
  const a = new QuietEquality();
  const b = new QuietEquality();
  return Number(looseObjectEquality(a, a)) * 10 + Number(looseObjectEquality(a, b)) + n;
}

export function quietEqualityControl(n: number): number {
  const a = new QuietEquality();
  const b = new QuietEquality();
  return Number(a === a) * 10 + Number(a === b) + n;
}

class SetterOnlyString {
  set toString(_next: unknown) {}
  valueOf(): number { return 7; }
}

class SetterOnlyNumber {
  set toString(_next: unknown) {}
  valueOf(): object { return {}; }
}

export function setterOnlyString(n: number): string {
  const receiver = new SetterOnlyString();
  const erased: any = receiver;
  return String(receiver) + ":" + String(erased);
}

export function setterOnlyStringControl(n: number): string {
  const receiver = new SetterOnlyString();
  return String(receiver.valueOf()) + ":" + String(receiver.valueOf());
}

export function setterOnlyNumeric(n: number): string {
  const erased: any = new SetterOnlyNumber();
  try { return String(Number(erased)); }
  catch (error) { return error instanceof TypeError ? "caught" : "other"; }
}

export function setterOnlyNumericControl(n: number): string {
  try { return String(Number(new Broken())); }
  catch (error) { return error instanceof TypeError ? "caught" : "other"; }
}
