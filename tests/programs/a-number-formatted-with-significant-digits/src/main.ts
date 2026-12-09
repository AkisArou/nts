// Runtime inputs keep conversion, rounding and notation visible to every backend.
export function varied(value: number, digits: number): string {
  const count = (digits >>> 0) % 100 + 1;
  return value.toPrecision(count) + "/" + value.toExponential(count - 1);
}

export function exactRounding(seed: number): string {
  const zero = seed | 0;
  const tie = 1.25 + (zero - zero);
  const below = tie - 2 ** -52;
  const above = tie + 2 ** -52;
  return tie.toPrecision(2) + "/" + below.toPrecision(2) + "/" + above.toPrecision(2)
    + "/" + (-tie).toExponential(1) + "/" + (-below).toExponential(1)
    + "/" + tie.toFixed(1) + "/" + below.toFixed(1) + "/" + above.toFixed(1)
    + "/" + (1.005 + (zero - zero)).toFixed(2);
}

export function notation(seed: number): string {
  const zero = (seed | 0) - (seed | 0);
  const upper = 9.5 + zero;
  const lower = 9.5e-7 + zero;
  const subnormal = Number.MIN_VALUE + zero;
  const maximum = Number.MAX_VALUE + zero;
  const negativeZero = -0 * ((seed >>> 0) + 1);
  return upper.toPrecision(1) + "/" + upper.toPrecision(2)
    + "/" + lower.toPrecision(1) + "/" + lower.toPrecision(2)
    + "/" + subnormal.toExponential() + "/" + subnormal.toExponential(100)
    + "/" + subnormal.toPrecision(100) + "/" + maximum.toPrecision(100)
    + "/" + negativeZero.toPrecision(3) + "/" + negativeZero.toExponential(3);
}

function missing(calls: number[]): undefined {
  calls.push(1);
  return undefined;
}

export function defaults(value: number, selector: number): string {
  const digits: number | undefined = (selector & 1) === 0 ? undefined : 2;
  const calls: number[] = [];
  return value.toPrecision() + "/" + value.toPrecision(undefined) + "/" + value.toPrecision(digits)
    + "/" + value.toPrecision(void 0) + "/" + value.toPrecision(missing(calls))
    + "/" + value.toExponential() + "/" + value.toExponential(undefined) + "/" + value.toExponential(digits)
    + "/" + value.toExponential(void 0) + "/" + value.toExponential(missing(calls)) + "/" + calls.join(",");
}

export function spreadWidths(value: number, selector: number): string {
  const digits: [number] = [2];
  const empty: [] = [];
  const missing: [undefined] = [undefined];
  const optional: [number | undefined] = [(selector & 1) === 0 ? undefined : 2];
  const text: [string | undefined] = [(selector & 1) === 0 ? undefined : "2"];
  // @ts-expect-error A supplied string takes ToNumber while undefined selects the default.
  const coerced = value.toPrecision(...text);
  return value.toPrecision(...digits) + "/" + value.toExponential(...digits)
    + "/" + value.toPrecision(...empty) + "/" + value.toExponential(...empty)
    + "/" + value.toPrecision(...missing) + "/" + value.toExponential(...missing)
    + "/" + value.toPrecision(...optional) + "/" + value.toExponential(...optional) + "/" + coerced;
}

export function spreadLiveLengths(value: number, selector: number): string {
  const required: [number] = [2];
  if ((selector & 1) !== 0) required.pop();
  const empty: [] = [];
  const alias: number[] = empty;
  if ((selector & 2) !== 0) alias.push(2);
  return required.length + "/" + value.toPrecision(...required) + "/" + value.toExponential(...required)
    + "/" + alias.length + "/" + value.toPrecision(...empty) + "/" + value.toExponential(...empty);
}

function replaceWidth(values: number[]): number {
  values.pop();
  values.push(4);
  return 3;
}

export function spreadCapture(value: number, selector: number): string {
  const first: [] = [];
  const alias: number[] = first;
  if ((selector & 1) !== 0) alias.push(2);
  const precise = value.toPrecision(...first, replaceWidth(alias));

  const empty: [] = [];
  const second: [] = [];
  const secondAlias: number[] = second;
  if ((selector & 2) !== 0) secondAlias.push(2);
  const exponential = value.toExponential(...empty, ...second, replaceWidth(secondAlias));

  const explicitUndefined: [undefined] = [undefined];
  // @ts-expect-error The supplied undefined width takes the default even when more arguments run.
  const fallback = value.toPrecision(...explicitUndefined, 2);
  return precise + "/" + alias[0] + "/" + exponential + "/" + secondAlias[0] + "/" + fallback;
}

export function rangeOrdering(selector: number): string {
  const value = (selector & 1) === 0 ? 1.25 : Infinity;
  const digits = (selector & 2) === 0 ? 101 : NaN;
  let precise: string;
  let exponential: string;
  try { precise = value.toPrecision(digits); }
  catch (error) { precise = (error as RangeError).message; }
  try { exponential = value.toExponential(digits); }
  catch (error) { exponential = (error as RangeError).message; }
  return precise + "/" + exponential;
}

export function primitiveCoercion(selector: number): string {
  const digits: any = (selector & 1) === 0 ? "2.9" : null;
  let precise: string;
  try { precise = (1.25).toPrecision(digits); }
  catch (error) { precise = (error as RangeError).message; }
  return precise + "/" + (1.25).toExponential(digits);
}

export function coercionCanThrow(selector: number): string {
  const value = (selector & 1) === 0 ? 1.25 : NaN;
  const digits: any = (selector & 2) === 0 ? 2 : Symbol("digits");
  let precise: string;
  let exponential: string;
  try { precise = value.toPrecision(digits); }
  catch (error) { precise = (error as TypeError).message; }
  try { exponential = value.toExponential(digits); }
  catch (error) { exponential = (error as TypeError).message; }
  return precise + "/" + exponential;
}

function receiver(value: number, trace: number[]): number {
  trace.push(3);
  return value;
}

function width(trace: number[]): any {
  trace.push(1);
  return Symbol("width");
}

function extra(trace: number[]): void {
  trace.push(2);
}

export function evaluationOrder(value: number): string {
  const trace: number[] = [];
  let result: string;
  try {
    // @ts-expect-error Surplus arguments run before the width's conversion throws.
    result = receiver(value, trace).toPrecision(width(trace), extra(trace));
  } catch (error) {
    result = (error as TypeError).name;
  }
  return result + "/" + trace.join(",");
}

function emptyExtra(trace: number[]): [] {
  trace.push(2);
  return [];
}

export function spreadEvaluationOrder(value: number): string {
  const trace: number[] = [];
  let result: string;
  try {
    result = value.toPrecision(width(trace), ...emptyExtra(trace));
  } catch (error) {
    result = (error as TypeError).name;
  }
  return result + "/" + trace.join(",");
}
