function offset(n: number): number { return n + 4; }
function negate(flag: boolean): boolean { return !flag; }
function lexicalTag(_pieces: TemplateStringsArray): string { return "lexical"; }
function signatureTag(_pieces: TemplateStringsArray): string { return "signature"; }

const Choice = { One: 27 };
namespace Subject {
    declare function offset(n: number): number;
    declare function negate(flag: boolean): boolean;
    declare const lexicalTag: typeof signatureTag;
    declare const enum Choice { One = 13 }

    export function numberRead(n: number): number { return offset(n); }
    export function booleanRead(flag: boolean): boolean { return negate(flag); }
    export function templateRead(): string { return (lexicalTag)`hello`; }
    export function dotRead(): number { return Choice.One; }
    export function bracketRead(): number { return Choice["One"]; }
}

namespace WithoutShadow {
    declare const enum BareChoice { One = 13 }
    export function bareDotRead(): number { return BareChoice.One; }
    export function bareBracketRead(): number { return BareChoice["One"]; }
}

export function throughAmbientNumber(n: number): number { return Subject.numberRead(n); }
export function numberControl(n: number): number { return offset(n); }
export function throughAmbientBoolean(flag: boolean): boolean { return Subject.booleanRead(flag); }
export function booleanControl(flag: boolean): boolean { return negate(flag); }
export function throughAmbientTag(): string { return Subject.templateRead(); }
export function tagControl(): string { return (lexicalTag)`hello`; }
export function shadowedDot(): number { return Subject.dotRead(); }
export function shadowedBracket(): number { return Subject.bracketRead(); }
export function unshadowedDot(): number { return WithoutShadow.bareDotRead(); }
export function unshadowedBracket(): number { return WithoutShadow.bareBracketRead(); }
export function enclosingChoice(): number { return Choice.One; }
const enum ControlChoice { One = 13 }
export function enumControl(): number { return ControlChoice.One; }
