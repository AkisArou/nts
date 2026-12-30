import { readParseFloat, readParseInt } from "./aliases.ts";

export function identities(): boolean {
  return Number.parseFloat === readParseFloat()
    && parseInt === readParseInt()
    && Number.parseFloat === parseFloat
    && Number.parseInt === parseInt;
}

export function parseIntegerCallback(): string {
  return ["10", "10", "10"].map(parseInt).join(",");
}

export function parseIntegerControl(): string {
  return ["10", "10", "10"].map((text, radix) => parseInt(text, radix)).join(",");
}

export function parseFloatCallback(): string {
  return ["1.25x", "0x10", "  -2.5e+1Z"].map(parseFloat).join(",");
}

export function parseFloatControl(): string {
  return ["1.25x", "0x10", "  -2.5e+1Z"].map(text => parseFloat(text)).join(",");
}

export function numberCallback(): string {
  return [" 12 ", "0x10", "12x"].map(Number).join(",");
}

class NumberInput {
  constructor(private readonly value: number) {}
  valueOf(): number {
    return this.value;
  }
  toString(): string {
    return "7";
  }
}

export function numberValueUsesTheNumberHint(n: number): number {
  const convert = Number;
  return convert(new NumberInput(n));
}

export function numberValueUsesTheNumberHintControl(n: number): number {
  return Number(new NumberInput(n));
}

export function numberPrototypeReadsTheBoxedPayload(n: number): number {
  return Number.prototype.valueOf.call(new Number(n));
}

export function numberPrototypeReadsTheBoxedPayloadControl(n: number): number {
  return new Number(n).valueOf();
}

export function numberControl(): string {
  return [" 12 ", "0x10", "12x"].map(text => Number(text)).join(",");
}

interface TextParser {
  parse: (text: string) => number;
}

export function numberInCallableField(text: string): number {
  const parser: TextParser = { parse: Number };
  return parser.parse(text);
}

export function numberInCallableFieldControl(text: string): number {
  const parser: TextParser = { parse: value => Number(value) };
  return parser.parse(text);
}

export function numberArgumentPresence(): string {
  const convert = Number;
  return convert() + ":" + convert(undefined);
}

export function numberArgumentPresenceControl(): string {
  return Number("0") + ":" + Number("invalid");
}

export function predicateCallback(): string {
  return [1.5, 2, NaN, 4].filter(Number.isInteger).join(",");
}

export function predicateControl(): string {
  return [1.5, 2, NaN, 4].filter(value => Number.isInteger(value)).join(",");
}

export function inherited(value: number): boolean {
  const method = value.toFixed;
  return method === Number.prototype.toFixed && method.call(value, 2) === value.toFixed(2);
}

let trace = "";

function readReceiver(): number {
  trace += "receiver";
  return 1;
}

function readSeed(): number {
  trace += "seed";
  return 0;
}

export function reduceReadsCallbackBeforeSeed(): string {
  trace = "";
  const values: number[] = [];
  values.reduce(readReceiver().valueOf, readSeed());
  return trace;
}

export function reduceEvaluationOrderControl(): string {
  trace = "";
  const values: number[] = [];
  readReceiver();
  values.reduce(() => 0, readSeed());
  return trace;
}
