// What an object's own keys are is a fact about the object, whatever type it
// is held at: the class or literal that made it, not the interface it is read
// through. Each function here makes an object one way, passes it to a reader
// typed at an interface whose properties are all optional, and asks for its
// keys in every way there is: `in`, `hasOwn`, `Object.keys`, `values`,
// `for...in`, a spread, and `JSON.stringify`.
//
// Generated: each way by each route by each read, less those the compiler
// refuses by name.
//
// The control reads the object at its own type.

interface OMadeCopied {
  aMadeCopied?: number;
  bMadeCopied?: number;
}

class KMadeCopied { aMadeCopied: number = 1; bMadeCopied: number = 2; }

function readMadeCopied(o: OMadeCopied): string {
  return JSON.stringify({ ...o });
}

export function madeCopied(n: number): string {
  return readMadeCopied(new KMadeCopied());
}

interface OMade {
  aMade?: number;
  bMade?: number;
}

class KMade { aMade: number = 1; bMade: number = 2; }

function readMade(o: OMade): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aMade" in o} ${"bMade" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aMade")} ${Object.hasOwn(o, "bMade")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function made(n: number): string {
  return readMade(new KMade());
}

interface OMadeMixedCopied {
  aMadeMixedCopied?: number | string;
  bMadeMixedCopied?: number | string;
}

class KMadeMixedCopied { aMadeMixedCopied: number | string = 1; bMadeMixedCopied: number | string = 2; }

function readMadeMixedCopied(o: OMadeMixedCopied): string {
  return JSON.stringify({ ...o });
}

export function madeMixedCopied(n: number): string {
  return readMadeMixedCopied(new KMadeMixedCopied());
}

interface OMadeMixed {
  aMadeMixed?: number | string;
  bMadeMixed?: number | string;
}

class KMadeMixed { aMadeMixed: number | string = 1; bMadeMixed: number | string = 2; }

function readMadeMixed(o: OMadeMixed): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aMadeMixed" in o} ${"bMadeMixed" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aMadeMixed")} ${Object.hasOwn(o, "bMadeMixed")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function madeMixed(n: number): string {
  return readMadeMixed(new KMadeMixed());
}

interface OMadeInAnArrayCopied {
  aMadeInAnArrayCopied?: number | string;
  bMadeInAnArrayCopied?: number | string;
}

class KMadeInAnArrayCopied { aMadeInAnArrayCopied: number | string = 1; bMadeInAnArrayCopied: number | string = 2; }

function readMadeInAnArrayCopied(o: OMadeInAnArrayCopied): string {
  return JSON.stringify({ ...o });
}

export function madeInAnArrayCopied(n: number): string {
  const held: OMadeInAnArrayCopied[] = [new KMadeInAnArrayCopied()];
  return readMadeInAnArrayCopied(held[0]!);
}

interface OMadeInAnArray {
  aMadeInAnArray?: number | string;
  bMadeInAnArray?: number | string;
}

class KMadeInAnArray { aMadeInAnArray: number | string = 1; bMadeInAnArray: number | string = 2; }

function readMadeInAnArray(o: OMadeInAnArray): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aMadeInAnArray" in o} ${"bMadeInAnArray" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aMadeInAnArray")} ${Object.hasOwn(o, "bMadeInAnArray")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function madeInAnArray(n: number): string {
  const held: OMadeInAnArray[] = [new KMadeInAnArray()];
  return readMadeInAnArray(held[0]!);
}

interface OMadeInAFieldCopied {
  aMadeInAFieldCopied?: number | string;
  bMadeInAFieldCopied?: number | string;
}

class KMadeInAFieldCopied { aMadeInAFieldCopied: number | string = 1; bMadeInAFieldCopied: number | string = 2; }

function readMadeInAFieldCopied(o: OMadeInAFieldCopied): string {
  return JSON.stringify({ ...o });
}

class HMadeInAFieldCopied {
  o: OMadeInAFieldCopied;
  constructor(o: OMadeInAFieldCopied) {
    this.o = o;
  }
}

export function madeInAFieldCopied(n: number): string {
  return readMadeInAFieldCopied(new HMadeInAFieldCopied(new KMadeInAFieldCopied()).o);
}

interface OMadeInAField {
  aMadeInAField?: number | string;
  bMadeInAField?: number | string;
}

class KMadeInAField { aMadeInAField: number | string = 1; bMadeInAField: number | string = 2; }

function readMadeInAField(o: OMadeInAField): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aMadeInAField" in o} ${"bMadeInAField" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aMadeInAField")} ${Object.hasOwn(o, "bMadeInAField")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

class HMadeInAField {
  o: OMadeInAField;
  constructor(o: OMadeInAField) {
    this.o = o;
  }
}

export function madeInAField(n: number): string {
  return readMadeInAField(new HMadeInAField(new KMadeInAField()).o);
}

interface OReordered {
  aReordered?: number;
  bReordered?: number;
}

class KReordered { bReordered: number = 2; aReordered: number = 1; }

function readReordered(o: OReordered): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aReordered" in o} ${"bReordered" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aReordered")} ${Object.hasOwn(o, "bReordered")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function reordered(n: number): string {
  return readReordered(new KReordered());
}

interface OExtra {
  aExtra?: number;
  bExtra?: number;
}

class KExtra { zExtra: number = 0; bExtra: number = 2; mExtra: number = 5; aExtra: number = 1; }

function readExtra(o: OExtra): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aExtra" in o} ${"bExtra" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aExtra")} ${Object.hasOwn(o, "bExtra")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function extra(n: number): string {
  return readExtra(new KExtra());
}

interface ODerivedCopied {
  aDerivedCopied?: number;
  bDerivedCopied?: number;
}

class BDerivedCopied { aDerivedCopied: number = 1; } class KDerivedCopied extends BDerivedCopied { bDerivedCopied: number = 2; }

function readDerivedCopied(o: ODerivedCopied): string {
  return JSON.stringify({ ...o });
}

export function derivedCopied(n: number): string {
  return readDerivedCopied(new KDerivedCopied());
}

interface ODerived {
  aDerived?: number;
  bDerived?: number;
}

class BDerived { aDerived: number = 1; } class KDerived extends BDerived { bDerived: number = 2; }

function readDerived(o: ODerived): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aDerived" in o} ${"bDerived" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aDerived")} ${Object.hasOwn(o, "bDerived")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function derived(n: number): string {
  return readDerived(new KDerived());
}

interface ODerivedMixedCopied {
  aDerivedMixedCopied?: number | string;
  bDerivedMixedCopied?: number | string;
}

class BDerivedMixedCopied { aDerivedMixedCopied: number | string = 1; } class KDerivedMixedCopied extends BDerivedMixedCopied { bDerivedMixedCopied: number | string = 2; }

function readDerivedMixedCopied(o: ODerivedMixedCopied): string {
  return JSON.stringify({ ...o });
}

export function derivedMixedCopied(n: number): string {
  return readDerivedMixedCopied(new KDerivedMixedCopied());
}

interface ODerivedMixed {
  aDerivedMixed?: number | string;
  bDerivedMixed?: number | string;
}

class BDerivedMixed { aDerivedMixed: number | string = 1; } class KDerivedMixed extends BDerivedMixed { bDerivedMixed: number | string = 2; }

function readDerivedMixed(o: ODerivedMixed): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aDerivedMixed" in o} ${"bDerivedMixed" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aDerivedMixed")} ${Object.hasOwn(o, "bDerivedMixed")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function derivedMixed(n: number): string {
  return readDerivedMixed(new KDerivedMixed());
}

interface ODerivedInAnArrayCopied {
  aDerivedInAnArrayCopied?: number | string;
  bDerivedInAnArrayCopied?: number | string;
}

class BDerivedInAnArrayCopied { aDerivedInAnArrayCopied: number | string = 1; } class KDerivedInAnArrayCopied extends BDerivedInAnArrayCopied { bDerivedInAnArrayCopied: number | string = 2; }

function readDerivedInAnArrayCopied(o: ODerivedInAnArrayCopied): string {
  return JSON.stringify({ ...o });
}

export function derivedInAnArrayCopied(n: number): string {
  const held: ODerivedInAnArrayCopied[] = [new KDerivedInAnArrayCopied()];
  return readDerivedInAnArrayCopied(held[0]!);
}

interface ODerivedInAnArray {
  aDerivedInAnArray?: number | string;
  bDerivedInAnArray?: number | string;
}

class BDerivedInAnArray { aDerivedInAnArray: number | string = 1; } class KDerivedInAnArray extends BDerivedInAnArray { bDerivedInAnArray: number | string = 2; }

function readDerivedInAnArray(o: ODerivedInAnArray): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aDerivedInAnArray" in o} ${"bDerivedInAnArray" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aDerivedInAnArray")} ${Object.hasOwn(o, "bDerivedInAnArray")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function derivedInAnArray(n: number): string {
  const held: ODerivedInAnArray[] = [new KDerivedInAnArray()];
  return readDerivedInAnArray(held[0]!);
}

interface ODerivedInAFieldCopied {
  aDerivedInAFieldCopied?: number | string;
  bDerivedInAFieldCopied?: number | string;
}

class BDerivedInAFieldCopied { aDerivedInAFieldCopied: number | string = 1; } class KDerivedInAFieldCopied extends BDerivedInAFieldCopied { bDerivedInAFieldCopied: number | string = 2; }

function readDerivedInAFieldCopied(o: ODerivedInAFieldCopied): string {
  return JSON.stringify({ ...o });
}

class HDerivedInAFieldCopied {
  o: ODerivedInAFieldCopied;
  constructor(o: ODerivedInAFieldCopied) {
    this.o = o;
  }
}

export function derivedInAFieldCopied(n: number): string {
  return readDerivedInAFieldCopied(new HDerivedInAFieldCopied(new KDerivedInAFieldCopied()).o);
}

interface ODerivedInAField {
  aDerivedInAField?: number | string;
  bDerivedInAField?: number | string;
}

class BDerivedInAField { aDerivedInAField: number | string = 1; } class KDerivedInAField extends BDerivedInAField { bDerivedInAField: number | string = 2; }

function readDerivedInAField(o: ODerivedInAField): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aDerivedInAField" in o} ${"bDerivedInAField" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aDerivedInAField")} ${Object.hasOwn(o, "bDerivedInAField")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

class HDerivedInAField {
  o: ODerivedInAField;
  constructor(o: ODerivedInAField) {
    this.o = o;
  }
}

export function derivedInAField(n: number): string {
  return readDerivedInAField(new HDerivedInAField(new KDerivedInAField()).o);
}

interface ODerivedExtra {
  aDerivedExtra?: number;
  bDerivedExtra?: number;
}

class BDerivedExtra { bDerivedExtra: number = 1; } class KDerivedExtra extends BDerivedExtra { aDerivedExtra: number = 2; cDerivedExtra: number = 3; }

function readDerivedExtra(o: ODerivedExtra): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aDerivedExtra" in o} ${"bDerivedExtra" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aDerivedExtra")} ${Object.hasOwn(o, "bDerivedExtra")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function derivedExtra(n: number): string {
  return readDerivedExtra(new KDerivedExtra());
}

interface OConstructed {
  aConstructed?: number;
  bConstructed?: number;
}

class KConstructed { aConstructed: number; bConstructed: number; constructor(one: number, two: number) { this.aConstructed = one; this.bConstructed = two; } }

function readConstructed(o: OConstructed): string {
  let text = "";
  text += `${"aConstructed" in o} ${"bConstructed" in o}` + " ";
  text += `${Object.hasOwn(o, "aConstructed")} ${Object.hasOwn(o, "bConstructed")}` + " ";
  return text;
}

export function constructed(n: number): string {
  return readConstructed(new KConstructed(n, 2));
}

interface OConstructedMixed {
  aConstructedMixed?: number | string;
  bConstructedMixed?: number | string;
}

class KConstructedMixed { aConstructedMixed: number | string; bConstructedMixed: number | string; constructor(one: number | string, two: number | string) { this.aConstructedMixed = one; this.bConstructedMixed = two; } }

function readConstructedMixed(o: OConstructedMixed): string {
  let text = "";
  text += `${"aConstructedMixed" in o} ${"bConstructedMixed" in o}` + " ";
  text += `${Object.hasOwn(o, "aConstructedMixed")} ${Object.hasOwn(o, "bConstructedMixed")}` + " ";
  return text;
}

export function constructedMixed(n: number): string {
  return readConstructedMixed(new KConstructedMixed(n, 2));
}

interface OConstructedInAnArray {
  aConstructedInAnArray?: number | string;
  bConstructedInAnArray?: number | string;
}

class KConstructedInAnArray { aConstructedInAnArray: number | string; bConstructedInAnArray: number | string; constructor(one: number | string, two: number | string) { this.aConstructedInAnArray = one; this.bConstructedInAnArray = two; } }

function readConstructedInAnArray(o: OConstructedInAnArray): string {
  let text = "";
  text += `${"aConstructedInAnArray" in o} ${"bConstructedInAnArray" in o}` + " ";
  text += `${Object.hasOwn(o, "aConstructedInAnArray")} ${Object.hasOwn(o, "bConstructedInAnArray")}` + " ";
  return text;
}

export function constructedInAnArray(n: number): string {
  const held: OConstructedInAnArray[] = [new KConstructedInAnArray(n, 2)];
  return readConstructedInAnArray(held[0]!);
}

interface OConstructedInAField {
  aConstructedInAField?: number | string;
  bConstructedInAField?: number | string;
}

class KConstructedInAField { aConstructedInAField: number | string; bConstructedInAField: number | string; constructor(one: number | string, two: number | string) { this.aConstructedInAField = one; this.bConstructedInAField = two; } }

function readConstructedInAField(o: OConstructedInAField): string {
  let text = "";
  text += `${"aConstructedInAField" in o} ${"bConstructedInAField" in o}` + " ";
  text += `${Object.hasOwn(o, "aConstructedInAField")} ${Object.hasOwn(o, "bConstructedInAField")}` + " ";
  return text;
}

class HConstructedInAField {
  o: OConstructedInAField;
  constructor(o: OConstructedInAField) {
    this.o = o;
  }
}

export function constructedInAField(n: number): string {
  return readConstructedInAField(new HConstructedInAField(new KConstructedInAField(n, 2)).o);
}

interface OGeneric {
  aGeneric?: number;
  bGeneric?: number;
}

class KGeneric<U> { aGeneric: U; bGeneric: number = 2; constructor(one: U) { this.aGeneric = one; } }

function readGeneric(o: OGeneric): string {
  let text = "";
  text += `${"aGeneric" in o} ${"bGeneric" in o}` + " ";
  text += `${Object.hasOwn(o, "aGeneric")} ${Object.hasOwn(o, "bGeneric")}` + " ";
  return text;
}

export function generic(n: number): string {
  return readGeneric(new KGeneric<number>(n));
}

interface OGenericMixed {
  aGenericMixed?: number | string;
  bGenericMixed?: number | string;
}

class KGenericMixed<U> { aGenericMixed: U; bGenericMixed: number | string = 2; constructor(one: U) { this.aGenericMixed = one; } }

function readGenericMixed(o: OGenericMixed): string {
  let text = "";
  text += `${"aGenericMixed" in o} ${"bGenericMixed" in o}` + " ";
  text += `${Object.hasOwn(o, "aGenericMixed")} ${Object.hasOwn(o, "bGenericMixed")}` + " ";
  return text;
}

export function genericMixed(n: number): string {
  return readGenericMixed(new KGenericMixed<number | string>(n));
}

interface OGenericInAnArray {
  aGenericInAnArray?: number | string;
  bGenericInAnArray?: number | string;
}

class KGenericInAnArray<U> { aGenericInAnArray: U; bGenericInAnArray: number | string = 2; constructor(one: U) { this.aGenericInAnArray = one; } }

function readGenericInAnArray(o: OGenericInAnArray): string {
  let text = "";
  text += `${"aGenericInAnArray" in o} ${"bGenericInAnArray" in o}` + " ";
  text += `${Object.hasOwn(o, "aGenericInAnArray")} ${Object.hasOwn(o, "bGenericInAnArray")}` + " ";
  return text;
}

export function genericInAnArray(n: number): string {
  const held: OGenericInAnArray[] = [new KGenericInAnArray<number | string>(n)];
  return readGenericInAnArray(held[0]!);
}

interface OGenericInAField {
  aGenericInAField?: number | string;
  bGenericInAField?: number | string;
}

class KGenericInAField<U> { aGenericInAField: U; bGenericInAField: number | string = 2; constructor(one: U) { this.aGenericInAField = one; } }

function readGenericInAField(o: OGenericInAField): string {
  let text = "";
  text += `${"aGenericInAField" in o} ${"bGenericInAField" in o}` + " ";
  text += `${Object.hasOwn(o, "aGenericInAField")} ${Object.hasOwn(o, "bGenericInAField")}` + " ";
  return text;
}

class HGenericInAField {
  o: OGenericInAField;
  constructor(o: OGenericInAField) {
    this.o = o;
  }
}

export function genericInAField(n: number): string {
  return readGenericInAField(new HGenericInAField(new KGenericInAField<number | string>(n)).o);
}

interface OSomeWrittenCopied {
  aSomeWrittenCopied?: number;
  bSomeWrittenCopied?: number;
}

class KSomeWrittenCopied { aSomeWrittenCopied: number = 1; bSomeWrittenCopied?: number; constructor(two: boolean) { if (two) this.bSomeWrittenCopied = 2; } }

function readSomeWrittenCopied(o: OSomeWrittenCopied): string {
  return JSON.stringify({ ...o });
}

export function someWrittenCopied(n: number): string {
  return readSomeWrittenCopied(new KSomeWrittenCopied(n > 1));
}

interface OSomeWritten {
  aSomeWritten?: number;
  bSomeWritten?: number;
}

class KSomeWritten { aSomeWritten: number = 1; bSomeWritten?: number; constructor(two: boolean) { if (two) this.bSomeWritten = 2; } }

function readSomeWritten(o: OSomeWritten): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aSomeWritten" in o} ${"bSomeWritten" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aSomeWritten")} ${Object.hasOwn(o, "bSomeWritten")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function someWritten(n: number): string {
  return readSomeWritten(new KSomeWritten(n > 1));
}

interface OUnwrittenCopied {
  aUnwrittenCopied?: number;
  bUnwrittenCopied?: number;
}

class KUnwrittenCopied { aUnwrittenCopied: number = 1; declare bUnwrittenCopied?: number; }

function readUnwrittenCopied(o: OUnwrittenCopied): string {
  return JSON.stringify({ ...o });
}

export function unwrittenCopied(n: number): string {
  return readUnwrittenCopied(new KUnwrittenCopied());
}

interface OUnwritten {
  aUnwritten?: number;
  bUnwritten?: number;
}

class KUnwritten { aUnwritten: number = 1; declare bUnwritten?: number; }

function readUnwritten(o: OUnwritten): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aUnwritten" in o} ${"bUnwritten" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aUnwritten")} ${Object.hasOwn(o, "bUnwritten")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function unwritten(n: number): string {
  return readUnwritten(new KUnwritten());
}

interface OUnwrittenMixedCopied {
  aUnwrittenMixedCopied?: number | string;
  bUnwrittenMixedCopied?: number | string;
}

class KUnwrittenMixedCopied { aUnwrittenMixedCopied: number | string = 1; declare bUnwrittenMixedCopied?: number | string; }

function readUnwrittenMixedCopied(o: OUnwrittenMixedCopied): string {
  return JSON.stringify({ ...o });
}

export function unwrittenMixedCopied(n: number): string {
  return readUnwrittenMixedCopied(new KUnwrittenMixedCopied());
}

interface OUnwrittenMixed {
  aUnwrittenMixed?: number | string;
  bUnwrittenMixed?: number | string;
}

class KUnwrittenMixed { aUnwrittenMixed: number | string = 1; declare bUnwrittenMixed?: number | string; }

function readUnwrittenMixed(o: OUnwrittenMixed): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aUnwrittenMixed" in o} ${"bUnwrittenMixed" in o}` + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aUnwrittenMixed")} ${Object.hasOwn(o, "bUnwrittenMixed")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function unwrittenMixed(n: number): string {
  return readUnwrittenMixed(new KUnwrittenMixed());
}

interface OUnwrittenInAnArrayCopied {
  aUnwrittenInAnArrayCopied?: number | string;
  bUnwrittenInAnArrayCopied?: number | string;
}

class KUnwrittenInAnArrayCopied { aUnwrittenInAnArrayCopied: number | string = 1; declare bUnwrittenInAnArrayCopied?: number | string; }

function readUnwrittenInAnArrayCopied(o: OUnwrittenInAnArrayCopied): string {
  return JSON.stringify({ ...o });
}

export function unwrittenInAnArrayCopied(n: number): string {
  const held: OUnwrittenInAnArrayCopied[] = [new KUnwrittenInAnArrayCopied()];
  return readUnwrittenInAnArrayCopied(held[0]!);
}

interface OUnwrittenInAnArray {
  aUnwrittenInAnArray?: number | string;
  bUnwrittenInAnArray?: number | string;
}

class KUnwrittenInAnArray { aUnwrittenInAnArray: number | string = 1; declare bUnwrittenInAnArray?: number | string; }

function readUnwrittenInAnArray(o: OUnwrittenInAnArray): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aUnwrittenInAnArray" in o} ${"bUnwrittenInAnArray" in o}` + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aUnwrittenInAnArray")} ${Object.hasOwn(o, "bUnwrittenInAnArray")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function unwrittenInAnArray(n: number): string {
  const held: OUnwrittenInAnArray[] = [new KUnwrittenInAnArray()];
  return readUnwrittenInAnArray(held[0]!);
}

interface OUnwrittenInAFieldCopied {
  aUnwrittenInAFieldCopied?: number | string;
  bUnwrittenInAFieldCopied?: number | string;
}

class KUnwrittenInAFieldCopied { aUnwrittenInAFieldCopied: number | string = 1; declare bUnwrittenInAFieldCopied?: number | string; }

function readUnwrittenInAFieldCopied(o: OUnwrittenInAFieldCopied): string {
  return JSON.stringify({ ...o });
}

class HUnwrittenInAFieldCopied {
  o: OUnwrittenInAFieldCopied;
  constructor(o: OUnwrittenInAFieldCopied) {
    this.o = o;
  }
}

export function unwrittenInAFieldCopied(n: number): string {
  return readUnwrittenInAFieldCopied(new HUnwrittenInAFieldCopied(new KUnwrittenInAFieldCopied()).o);
}

interface OUnwrittenInAField {
  aUnwrittenInAField?: number | string;
  bUnwrittenInAField?: number | string;
}

class KUnwrittenInAField { aUnwrittenInAField: number | string = 1; declare bUnwrittenInAField?: number | string; }

function readUnwrittenInAField(o: OUnwrittenInAField): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aUnwrittenInAField" in o} ${"bUnwrittenInAField" in o}` + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aUnwrittenInAField")} ${Object.hasOwn(o, "bUnwrittenInAField")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

class HUnwrittenInAField {
  o: OUnwrittenInAField;
  constructor(o: OUnwrittenInAField) {
    this.o = o;
  }
}

export function unwrittenInAField(n: number): string {
  return readUnwrittenInAField(new HUnwrittenInAField(new KUnwrittenInAField()).o);
}

interface OLiteralCopied {
  aLiteralCopied?: number;
  bLiteralCopied?: number;
}

type KLiteralCopied = { aLiteralCopied: number; bLiteralCopied: number }; const makeLiteralCopied = (n: number): KLiteralCopied => ({ aLiteralCopied: n, bLiteralCopied: n + 1 });

function readLiteralCopied(o: OLiteralCopied): string {
  return JSON.stringify({ ...o });
}

export function literalCopied(n: number): string {
  return readLiteralCopied(makeLiteralCopied(n));
}

interface OLiteral {
  aLiteral?: number;
  bLiteral?: number;
}

type KLiteral = { aLiteral: number; bLiteral: number }; const makeLiteral = (n: number): KLiteral => ({ aLiteral: n, bLiteral: n + 1 });

function readLiteral(o: OLiteral): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aLiteral" in o} ${"bLiteral" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aLiteral")} ${Object.hasOwn(o, "bLiteral")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function literal(n: number): string {
  return readLiteral(makeLiteral(n));
}

interface OLiteralMixedCopied {
  aLiteralMixedCopied?: number | string;
  bLiteralMixedCopied?: number | string;
}

type KLiteralMixedCopied = { aLiteralMixedCopied: number | string; bLiteralMixedCopied: number | string }; const makeLiteralMixedCopied = (n: number): KLiteralMixedCopied => ({ aLiteralMixedCopied: n, bLiteralMixedCopied: n + 1 });

function readLiteralMixedCopied(o: OLiteralMixedCopied): string {
  return JSON.stringify({ ...o });
}

export function literalMixedCopied(n: number): string {
  return readLiteralMixedCopied(makeLiteralMixedCopied(n));
}

interface OLiteralMixed {
  aLiteralMixed?: number | string;
  bLiteralMixed?: number | string;
}

type KLiteralMixed = { aLiteralMixed: number | string; bLiteralMixed: number | string }; const makeLiteralMixed = (n: number): KLiteralMixed => ({ aLiteralMixed: n, bLiteralMixed: n + 1 });

function readLiteralMixed(o: OLiteralMixed): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aLiteralMixed" in o} ${"bLiteralMixed" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aLiteralMixed")} ${Object.hasOwn(o, "bLiteralMixed")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function literalMixed(n: number): string {
  return readLiteralMixed(makeLiteralMixed(n));
}

interface OLiteralInAnArrayCopied {
  aLiteralInAnArrayCopied?: number | string;
  bLiteralInAnArrayCopied?: number | string;
}

type KLiteralInAnArrayCopied = { aLiteralInAnArrayCopied: number | string; bLiteralInAnArrayCopied: number | string }; const makeLiteralInAnArrayCopied = (n: number): KLiteralInAnArrayCopied => ({ aLiteralInAnArrayCopied: n, bLiteralInAnArrayCopied: n + 1 });

function readLiteralInAnArrayCopied(o: OLiteralInAnArrayCopied): string {
  return JSON.stringify({ ...o });
}

export function literalInAnArrayCopied(n: number): string {
  const held: OLiteralInAnArrayCopied[] = [makeLiteralInAnArrayCopied(n)];
  return readLiteralInAnArrayCopied(held[0]!);
}

interface OLiteralInAnArray {
  aLiteralInAnArray?: number | string;
  bLiteralInAnArray?: number | string;
}

type KLiteralInAnArray = { aLiteralInAnArray: number | string; bLiteralInAnArray: number | string }; const makeLiteralInAnArray = (n: number): KLiteralInAnArray => ({ aLiteralInAnArray: n, bLiteralInAnArray: n + 1 });

function readLiteralInAnArray(o: OLiteralInAnArray): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aLiteralInAnArray" in o} ${"bLiteralInAnArray" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aLiteralInAnArray")} ${Object.hasOwn(o, "bLiteralInAnArray")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function literalInAnArray(n: number): string {
  const held: OLiteralInAnArray[] = [makeLiteralInAnArray(n)];
  return readLiteralInAnArray(held[0]!);
}

interface OLiteralInAFieldCopied {
  aLiteralInAFieldCopied?: number | string;
  bLiteralInAFieldCopied?: number | string;
}

type KLiteralInAFieldCopied = { aLiteralInAFieldCopied: number | string; bLiteralInAFieldCopied: number | string }; const makeLiteralInAFieldCopied = (n: number): KLiteralInAFieldCopied => ({ aLiteralInAFieldCopied: n, bLiteralInAFieldCopied: n + 1 });

function readLiteralInAFieldCopied(o: OLiteralInAFieldCopied): string {
  return JSON.stringify({ ...o });
}

class HLiteralInAFieldCopied {
  o: OLiteralInAFieldCopied;
  constructor(o: OLiteralInAFieldCopied) {
    this.o = o;
  }
}

export function literalInAFieldCopied(n: number): string {
  return readLiteralInAFieldCopied(new HLiteralInAFieldCopied(makeLiteralInAFieldCopied(n)).o);
}

interface OLiteralInAField {
  aLiteralInAField?: number | string;
  bLiteralInAField?: number | string;
}

type KLiteralInAField = { aLiteralInAField: number | string; bLiteralInAField: number | string }; const makeLiteralInAField = (n: number): KLiteralInAField => ({ aLiteralInAField: n, bLiteralInAField: n + 1 });

function readLiteralInAField(o: OLiteralInAField): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aLiteralInAField" in o} ${"bLiteralInAField" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aLiteralInAField")} ${Object.hasOwn(o, "bLiteralInAField")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

class HLiteralInAField {
  o: OLiteralInAField;
  constructor(o: OLiteralInAField) {
    this.o = o;
  }
}

export function literalInAField(n: number): string {
  return readLiteralInAField(new HLiteralInAField(makeLiteralInAField(n)).o);
}

interface OLiteralReorderedCopied {
  aLiteralReorderedCopied?: number;
  bLiteralReorderedCopied?: number;
}

type KLiteralReorderedCopied = { bLiteralReorderedCopied: number; aLiteralReorderedCopied: number }; const makeLiteralReorderedCopied = (n: number): KLiteralReorderedCopied => ({ bLiteralReorderedCopied: n, aLiteralReorderedCopied: n + 1 });

function readLiteralReorderedCopied(o: OLiteralReorderedCopied): string {
  return JSON.stringify({ ...o });
}

export function literalReorderedCopied(n: number): string {
  return readLiteralReorderedCopied(makeLiteralReorderedCopied(n));
}

interface OLiteralReordered {
  aLiteralReordered?: number;
  bLiteralReordered?: number;
}

type KLiteralReordered = { bLiteralReordered: number; aLiteralReordered: number }; const makeLiteralReordered = (n: number): KLiteralReordered => ({ bLiteralReordered: n, aLiteralReordered: n + 1 });

function readLiteralReordered(o: OLiteralReordered): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aLiteralReordered" in o} ${"bLiteralReordered" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aLiteralReordered")} ${Object.hasOwn(o, "bLiteralReordered")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function literalReordered(n: number): string {
  return readLiteralReordered(makeLiteralReordered(n));
}

interface OLiteralReorderedMixedCopied {
  aLiteralReorderedMixedCopied?: number | string;
  bLiteralReorderedMixedCopied?: number | string;
}

type KLiteralReorderedMixedCopied = { bLiteralReorderedMixedCopied: number | string; aLiteralReorderedMixedCopied: number | string }; const makeLiteralReorderedMixedCopied = (n: number): KLiteralReorderedMixedCopied => ({ bLiteralReorderedMixedCopied: n, aLiteralReorderedMixedCopied: n + 1 });

function readLiteralReorderedMixedCopied(o: OLiteralReorderedMixedCopied): string {
  return JSON.stringify({ ...o });
}

export function literalReorderedMixedCopied(n: number): string {
  return readLiteralReorderedMixedCopied(makeLiteralReorderedMixedCopied(n));
}

interface OLiteralReorderedMixed {
  aLiteralReorderedMixed?: number | string;
  bLiteralReorderedMixed?: number | string;
}

type KLiteralReorderedMixed = { bLiteralReorderedMixed: number | string; aLiteralReorderedMixed: number | string }; const makeLiteralReorderedMixed = (n: number): KLiteralReorderedMixed => ({ bLiteralReorderedMixed: n, aLiteralReorderedMixed: n + 1 });

function readLiteralReorderedMixed(o: OLiteralReorderedMixed): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aLiteralReorderedMixed" in o} ${"bLiteralReorderedMixed" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aLiteralReorderedMixed")} ${Object.hasOwn(o, "bLiteralReorderedMixed")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function literalReorderedMixed(n: number): string {
  return readLiteralReorderedMixed(makeLiteralReorderedMixed(n));
}

interface OLiteralReorderedInAnArrayCopied {
  aLiteralReorderedInAnArrayCopied?: number | string;
  bLiteralReorderedInAnArrayCopied?: number | string;
}

type KLiteralReorderedInAnArrayCopied = { bLiteralReorderedInAnArrayCopied: number | string; aLiteralReorderedInAnArrayCopied: number | string }; const makeLiteralReorderedInAnArrayCopied = (n: number): KLiteralReorderedInAnArrayCopied => ({ bLiteralReorderedInAnArrayCopied: n, aLiteralReorderedInAnArrayCopied: n + 1 });

function readLiteralReorderedInAnArrayCopied(o: OLiteralReorderedInAnArrayCopied): string {
  return JSON.stringify({ ...o });
}

export function literalReorderedInAnArrayCopied(n: number): string {
  const held: OLiteralReorderedInAnArrayCopied[] = [makeLiteralReorderedInAnArrayCopied(n)];
  return readLiteralReorderedInAnArrayCopied(held[0]!);
}

interface OLiteralReorderedInAnArray {
  aLiteralReorderedInAnArray?: number | string;
  bLiteralReorderedInAnArray?: number | string;
}

type KLiteralReorderedInAnArray = { bLiteralReorderedInAnArray: number | string; aLiteralReorderedInAnArray: number | string }; const makeLiteralReorderedInAnArray = (n: number): KLiteralReorderedInAnArray => ({ bLiteralReorderedInAnArray: n, aLiteralReorderedInAnArray: n + 1 });

function readLiteralReorderedInAnArray(o: OLiteralReorderedInAnArray): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aLiteralReorderedInAnArray" in o} ${"bLiteralReorderedInAnArray" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aLiteralReorderedInAnArray")} ${Object.hasOwn(o, "bLiteralReorderedInAnArray")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function literalReorderedInAnArray(n: number): string {
  const held: OLiteralReorderedInAnArray[] = [makeLiteralReorderedInAnArray(n)];
  return readLiteralReorderedInAnArray(held[0]!);
}

interface OLiteralReorderedInAFieldCopied {
  aLiteralReorderedInAFieldCopied?: number | string;
  bLiteralReorderedInAFieldCopied?: number | string;
}

type KLiteralReorderedInAFieldCopied = { bLiteralReorderedInAFieldCopied: number | string; aLiteralReorderedInAFieldCopied: number | string }; const makeLiteralReorderedInAFieldCopied = (n: number): KLiteralReorderedInAFieldCopied => ({ bLiteralReorderedInAFieldCopied: n, aLiteralReorderedInAFieldCopied: n + 1 });

function readLiteralReorderedInAFieldCopied(o: OLiteralReorderedInAFieldCopied): string {
  return JSON.stringify({ ...o });
}

class HLiteralReorderedInAFieldCopied {
  o: OLiteralReorderedInAFieldCopied;
  constructor(o: OLiteralReorderedInAFieldCopied) {
    this.o = o;
  }
}

export function literalReorderedInAFieldCopied(n: number): string {
  return readLiteralReorderedInAFieldCopied(new HLiteralReorderedInAFieldCopied(makeLiteralReorderedInAFieldCopied(n)).o);
}

interface OLiteralReorderedInAField {
  aLiteralReorderedInAField?: number | string;
  bLiteralReorderedInAField?: number | string;
}

type KLiteralReorderedInAField = { bLiteralReorderedInAField: number | string; aLiteralReorderedInAField: number | string }; const makeLiteralReorderedInAField = (n: number): KLiteralReorderedInAField => ({ bLiteralReorderedInAField: n, aLiteralReorderedInAField: n + 1 });

function readLiteralReorderedInAField(o: OLiteralReorderedInAField): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aLiteralReorderedInAField" in o} ${"bLiteralReorderedInAField" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aLiteralReorderedInAField")} ${Object.hasOwn(o, "bLiteralReorderedInAField")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

class HLiteralReorderedInAField {
  o: OLiteralReorderedInAField;
  constructor(o: OLiteralReorderedInAField) {
    this.o = o;
  }
}

export function literalReorderedInAField(n: number): string {
  return readLiteralReorderedInAField(new HLiteralReorderedInAField(makeLiteralReorderedInAField(n)).o);
}

interface OLiteralPartialCopied {
  aLiteralPartialCopied?: number;
  bLiteralPartialCopied?: number;
}

type KLiteralPartialCopied = { aLiteralPartialCopied: number; bLiteralPartialCopied?: number }; const makeLiteralPartialCopied = (n: number): KLiteralPartialCopied => ({ aLiteralPartialCopied: n });

function readLiteralPartialCopied(o: OLiteralPartialCopied): string {
  return JSON.stringify({ ...o });
}

export function literalPartialCopied(n: number): string {
  return readLiteralPartialCopied(makeLiteralPartialCopied(n));
}

interface OLiteralPartial {
  aLiteralPartial?: number;
  bLiteralPartial?: number;
}

type KLiteralPartial = { aLiteralPartial: number; bLiteralPartial?: number }; const makeLiteralPartial = (n: number): KLiteralPartial => ({ aLiteralPartial: n });

function readLiteralPartial(o: OLiteralPartial): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aLiteralPartial" in o} ${"bLiteralPartial" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aLiteralPartial")} ${Object.hasOwn(o, "bLiteralPartial")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function literalPartial(n: number): string {
  return readLiteralPartial(makeLiteralPartial(n));
}

interface OLiteralPartialMixedCopied {
  aLiteralPartialMixedCopied?: number | string;
  bLiteralPartialMixedCopied?: number | string;
}

type KLiteralPartialMixedCopied = { aLiteralPartialMixedCopied: number | string; bLiteralPartialMixedCopied?: number | string }; const makeLiteralPartialMixedCopied = (n: number): KLiteralPartialMixedCopied => ({ aLiteralPartialMixedCopied: n });

function readLiteralPartialMixedCopied(o: OLiteralPartialMixedCopied): string {
  return JSON.stringify({ ...o });
}

export function literalPartialMixedCopied(n: number): string {
  return readLiteralPartialMixedCopied(makeLiteralPartialMixedCopied(n));
}

interface OLiteralPartialMixed {
  aLiteralPartialMixed?: number | string;
  bLiteralPartialMixed?: number | string;
}

type KLiteralPartialMixed = { aLiteralPartialMixed: number | string; bLiteralPartialMixed?: number | string }; const makeLiteralPartialMixed = (n: number): KLiteralPartialMixed => ({ aLiteralPartialMixed: n });

function readLiteralPartialMixed(o: OLiteralPartialMixed): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aLiteralPartialMixed" in o} ${"bLiteralPartialMixed" in o}` + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aLiteralPartialMixed")} ${Object.hasOwn(o, "bLiteralPartialMixed")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function literalPartialMixed(n: number): string {
  return readLiteralPartialMixed(makeLiteralPartialMixed(n));
}

interface OLiteralPartialInAnArrayCopied {
  aLiteralPartialInAnArrayCopied?: number | string;
  bLiteralPartialInAnArrayCopied?: number | string;
}

type KLiteralPartialInAnArrayCopied = { aLiteralPartialInAnArrayCopied: number | string; bLiteralPartialInAnArrayCopied?: number | string }; const makeLiteralPartialInAnArrayCopied = (n: number): KLiteralPartialInAnArrayCopied => ({ aLiteralPartialInAnArrayCopied: n });

function readLiteralPartialInAnArrayCopied(o: OLiteralPartialInAnArrayCopied): string {
  return JSON.stringify({ ...o });
}

export function literalPartialInAnArrayCopied(n: number): string {
  const held: OLiteralPartialInAnArrayCopied[] = [makeLiteralPartialInAnArrayCopied(n)];
  return readLiteralPartialInAnArrayCopied(held[0]!);
}

interface OLiteralPartialInAnArray {
  aLiteralPartialInAnArray?: number | string;
  bLiteralPartialInAnArray?: number | string;
}

type KLiteralPartialInAnArray = { aLiteralPartialInAnArray: number | string; bLiteralPartialInAnArray?: number | string }; const makeLiteralPartialInAnArray = (n: number): KLiteralPartialInAnArray => ({ aLiteralPartialInAnArray: n });

function readLiteralPartialInAnArray(o: OLiteralPartialInAnArray): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aLiteralPartialInAnArray" in o} ${"bLiteralPartialInAnArray" in o}` + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aLiteralPartialInAnArray")} ${Object.hasOwn(o, "bLiteralPartialInAnArray")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function literalPartialInAnArray(n: number): string {
  const held: OLiteralPartialInAnArray[] = [makeLiteralPartialInAnArray(n)];
  return readLiteralPartialInAnArray(held[0]!);
}

interface OLiteralPartialInAFieldCopied {
  aLiteralPartialInAFieldCopied?: number | string;
  bLiteralPartialInAFieldCopied?: number | string;
}

type KLiteralPartialInAFieldCopied = { aLiteralPartialInAFieldCopied: number | string; bLiteralPartialInAFieldCopied?: number | string }; const makeLiteralPartialInAFieldCopied = (n: number): KLiteralPartialInAFieldCopied => ({ aLiteralPartialInAFieldCopied: n });

function readLiteralPartialInAFieldCopied(o: OLiteralPartialInAFieldCopied): string {
  return JSON.stringify({ ...o });
}

class HLiteralPartialInAFieldCopied {
  o: OLiteralPartialInAFieldCopied;
  constructor(o: OLiteralPartialInAFieldCopied) {
    this.o = o;
  }
}

export function literalPartialInAFieldCopied(n: number): string {
  return readLiteralPartialInAFieldCopied(new HLiteralPartialInAFieldCopied(makeLiteralPartialInAFieldCopied(n)).o);
}

interface OLiteralPartialInAField {
  aLiteralPartialInAField?: number | string;
  bLiteralPartialInAField?: number | string;
}

type KLiteralPartialInAField = { aLiteralPartialInAField: number | string; bLiteralPartialInAField?: number | string }; const makeLiteralPartialInAField = (n: number): KLiteralPartialInAField => ({ aLiteralPartialInAField: n });

function readLiteralPartialInAField(o: OLiteralPartialInAField): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aLiteralPartialInAField" in o} ${"bLiteralPartialInAField" in o}` + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aLiteralPartialInAField")} ${Object.hasOwn(o, "bLiteralPartialInAField")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

class HLiteralPartialInAField {
  o: OLiteralPartialInAField;
  constructor(o: OLiteralPartialInAField) {
    this.o = o;
  }
}

export function literalPartialInAField(n: number): string {
  return readLiteralPartialInAField(new HLiteralPartialInAField(makeLiteralPartialInAField(n)).o);
}

interface OSpreadCopied {
  aSpreadCopied?: number;
  bSpreadCopied?: number;
}

type KSpreadCopied = { aSpreadCopied: number; bSpreadCopied: number }; const makeSpreadCopied = (n: number): KSpreadCopied => { const from: KSpreadCopied = { aSpreadCopied: n, bSpreadCopied: 2 }; return { ...from }; };

function readSpreadCopied(o: OSpreadCopied): string {
  return JSON.stringify({ ...o });
}

export function spreadCopied(n: number): string {
  return readSpreadCopied(makeSpreadCopied(n));
}

interface OSpread {
  aSpread?: number;
  bSpread?: number;
}

type KSpread = { aSpread: number; bSpread: number }; const makeSpread = (n: number): KSpread => { const from: KSpread = { aSpread: n, bSpread: 2 }; return { ...from }; };

function readSpread(o: OSpread): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aSpread" in o} ${"bSpread" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aSpread")} ${Object.hasOwn(o, "bSpread")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function spread(n: number): string {
  return readSpread(makeSpread(n));
}

interface OSpreadMixedCopied {
  aSpreadMixedCopied?: number | string;
  bSpreadMixedCopied?: number | string;
}

type KSpreadMixedCopied = { aSpreadMixedCopied: number | string; bSpreadMixedCopied: number | string }; const makeSpreadMixedCopied = (n: number): KSpreadMixedCopied => { const from: KSpreadMixedCopied = { aSpreadMixedCopied: n, bSpreadMixedCopied: 2 }; return { ...from }; };

function readSpreadMixedCopied(o: OSpreadMixedCopied): string {
  return JSON.stringify({ ...o });
}

export function spreadMixedCopied(n: number): string {
  return readSpreadMixedCopied(makeSpreadMixedCopied(n));
}

interface OSpreadMixed {
  aSpreadMixed?: number | string;
  bSpreadMixed?: number | string;
}

type KSpreadMixed = { aSpreadMixed: number | string; bSpreadMixed: number | string }; const makeSpreadMixed = (n: number): KSpreadMixed => { const from: KSpreadMixed = { aSpreadMixed: n, bSpreadMixed: 2 }; return { ...from }; };

function readSpreadMixed(o: OSpreadMixed): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aSpreadMixed" in o} ${"bSpreadMixed" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aSpreadMixed")} ${Object.hasOwn(o, "bSpreadMixed")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function spreadMixed(n: number): string {
  return readSpreadMixed(makeSpreadMixed(n));
}

interface OSpreadInAnArrayCopied {
  aSpreadInAnArrayCopied?: number | string;
  bSpreadInAnArrayCopied?: number | string;
}

type KSpreadInAnArrayCopied = { aSpreadInAnArrayCopied: number | string; bSpreadInAnArrayCopied: number | string }; const makeSpreadInAnArrayCopied = (n: number): KSpreadInAnArrayCopied => { const from: KSpreadInAnArrayCopied = { aSpreadInAnArrayCopied: n, bSpreadInAnArrayCopied: 2 }; return { ...from }; };

function readSpreadInAnArrayCopied(o: OSpreadInAnArrayCopied): string {
  return JSON.stringify({ ...o });
}

export function spreadInAnArrayCopied(n: number): string {
  const held: OSpreadInAnArrayCopied[] = [makeSpreadInAnArrayCopied(n)];
  return readSpreadInAnArrayCopied(held[0]!);
}

interface OSpreadInAnArray {
  aSpreadInAnArray?: number | string;
  bSpreadInAnArray?: number | string;
}

type KSpreadInAnArray = { aSpreadInAnArray: number | string; bSpreadInAnArray: number | string }; const makeSpreadInAnArray = (n: number): KSpreadInAnArray => { const from: KSpreadInAnArray = { aSpreadInAnArray: n, bSpreadInAnArray: 2 }; return { ...from }; };

function readSpreadInAnArray(o: OSpreadInAnArray): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aSpreadInAnArray" in o} ${"bSpreadInAnArray" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aSpreadInAnArray")} ${Object.hasOwn(o, "bSpreadInAnArray")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function spreadInAnArray(n: number): string {
  const held: OSpreadInAnArray[] = [makeSpreadInAnArray(n)];
  return readSpreadInAnArray(held[0]!);
}

interface OSpreadInAFieldCopied {
  aSpreadInAFieldCopied?: number | string;
  bSpreadInAFieldCopied?: number | string;
}

type KSpreadInAFieldCopied = { aSpreadInAFieldCopied: number | string; bSpreadInAFieldCopied: number | string }; const makeSpreadInAFieldCopied = (n: number): KSpreadInAFieldCopied => { const from: KSpreadInAFieldCopied = { aSpreadInAFieldCopied: n, bSpreadInAFieldCopied: 2 }; return { ...from }; };

function readSpreadInAFieldCopied(o: OSpreadInAFieldCopied): string {
  return JSON.stringify({ ...o });
}

class HSpreadInAFieldCopied {
  o: OSpreadInAFieldCopied;
  constructor(o: OSpreadInAFieldCopied) {
    this.o = o;
  }
}

export function spreadInAFieldCopied(n: number): string {
  return readSpreadInAFieldCopied(new HSpreadInAFieldCopied(makeSpreadInAFieldCopied(n)).o);
}

interface OSpreadInAField {
  aSpreadInAField?: number | string;
  bSpreadInAField?: number | string;
}

type KSpreadInAField = { aSpreadInAField: number | string; bSpreadInAField: number | string }; const makeSpreadInAField = (n: number): KSpreadInAField => { const from: KSpreadInAField = { aSpreadInAField: n, bSpreadInAField: 2 }; return { ...from }; };

function readSpreadInAField(o: OSpreadInAField): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aSpreadInAField" in o} ${"bSpreadInAField" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aSpreadInAField")} ${Object.hasOwn(o, "bSpreadInAField")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

class HSpreadInAField {
  o: OSpreadInAField;
  constructor(o: OSpreadInAField) {
    this.o = o;
  }
}

export function spreadInAField(n: number): string {
  return readSpreadInAField(new HSpreadInAField(makeSpreadInAField(n)).o);
}

interface OWithMethodCopied {
  aWithMethodCopied?: number;
  bWithMethodCopied?: number;
}

class KWithMethodCopied { aWithMethodCopied: number = 1; bWithMethodCopied: number = 2; go(): number { return this.aWithMethodCopied; } }

function readWithMethodCopied(o: OWithMethodCopied): string {
  return JSON.stringify({ ...o });
}

export function withMethodCopied(n: number): string {
  return readWithMethodCopied(new KWithMethodCopied());
}

interface OWithMethod {
  aWithMethod?: number;
  bWithMethod?: number;
}

class KWithMethod { aWithMethod: number = 1; bWithMethod: number = 2; go(): number { return this.aWithMethod; } }

function readWithMethod(o: OWithMethod): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aWithMethod" in o} ${"bWithMethod" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aWithMethod")} ${Object.hasOwn(o, "bWithMethod")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function withMethod(n: number): string {
  return readWithMethod(new KWithMethod());
}

interface OWithGetterCopied {
  aWithGetterCopied?: number;
  bWithGetterCopied?: number;
}

class KWithGetterCopied { bWithGetterCopied: number = 2; get aWithGetterCopied(): number { return 1; } }

function readWithGetterCopied(o: OWithGetterCopied): string {
  return JSON.stringify({ ...o });
}

export function withGetterCopied(n: number): string {
  return readWithGetterCopied(new KWithGetterCopied());
}

interface OWithGetter {
  aWithGetter?: number;
  bWithGetter?: number;
}

class KWithGetter { bWithGetter: number = 2; get aWithGetter(): number { return 1; } }

function readWithGetter(o: OWithGetter): string {
  let text = "";
  for (const key in o) text += key + ".";
  text += `${"aWithGetter" in o} ${"bWithGetter" in o}` + " ";
  text += JSON.stringify(o) + " ";
  text += Object.keys(o).join() + " ";
  text += `${Object.hasOwn(o, "aWithGetter")} ${Object.hasOwn(o, "bWithGetter")}` + " ";
  for (const value of Object.values(o)) text += `${value},`;
  return text;
}

export function withGetter(n: number): string {
  return readWithGetter(new KWithGetter());
}

class Own {
  a = 1;
  b = 2;
}

export function control(n: number): string {
  const o = new Own();
  o.a = n;
  let text = Object.keys(o).join() + JSON.stringify(o);
  for (const key in o) text += key;
  return text;
}
