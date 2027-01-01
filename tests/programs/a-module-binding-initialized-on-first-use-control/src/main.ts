// Read before evaluation, through a call. A lexical binding is still in its
// temporal dead zone, while a var already holds undefined.
function readLexical(): number | undefined { return earlyLet; }
function readHoisted(): number | undefined { return earlyVar; }
function attemptEarlyRead(): boolean {
  try {
    readLexical();
    return false;
  } catch (error) {
    return error instanceof ReferenceError;
  }
}
const earlyLetThrew = attemptEarlyRead();
const beforeVar = readHoisted();
console.log("before", earlyLetThrew, beforeVar);
let earlyLet: number | undefined = undefined;
var earlyVar: number | undefined = undefined;
console.log("after", readLexical(), readHoisted());

let numeric: number | undefined = undefined;
let text: string | undefined = undefined;
let flag: boolean | undefined = undefined;
let record: { n: number } | undefined = undefined;
let list: number[] | undefined = undefined;
let mixed: number | string | undefined = undefined;

function readNumber(): () => number | undefined { return () => numeric; }
function fillNullish(n: number): void {
  numeric ??= n;
  text ??= String(n);
  flag ??= n > 0;
  record ??= { n };
  list ??= [n];
  mixed ??= n;
}

function fillFalsy(n: number): void {
  numeric ||= n;
  text ||= String(n);
  flag ||= n > 0;
  record ||= { n };
  list ||= [n];
  mixed ||= String(n);
}

function fillUndefined(n: number): void {
  if (numeric === undefined) numeric = n;
  if (text === undefined) text = String(n);
  if (flag === undefined) flag = n > 0;
  if (record === undefined) record = { n };
  if (list === undefined) list = [n];
  if (mixed === undefined) mixed = n;
}

function report(): void {
  const read = readNumber();
  const readText = () => text;
  const readFlag = () => flag;
  const readRecord = () => record;
  const readList = () => list;
  const readMixed = () => mixed;
  console.log(read(), readText(), readFlag(), readRecord()?.n, readList()?.length, readMixed());
}

function clear(): void {
  numeric = undefined;
  text = undefined;
  flag = undefined;
  record = undefined;
  list = undefined;
  mixed = undefined;
}

report();
fillNullish(0);
fillNullish(11);
report();
fillFalsy(12);
report();
clear();
fillFalsy(13);
fillFalsy(14);
report();
clear();
fillUndefined(15);
fillUndefined(16);
report();

export function observedInitialization(): boolean {
  const read = readNumber();
  return earlyLetThrew && beforeVar === undefined &&
    read() === 15 && text === "15" && flag === true &&
    record?.n === 15 && list?.length === 1 && mixed === 15;
}
