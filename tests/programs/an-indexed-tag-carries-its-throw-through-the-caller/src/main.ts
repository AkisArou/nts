function tag(s: TemplateStringsArray, ...xs: number[]): number { if (xs[0] === 1) throw new RangeError("tag"); return 10 * s.length + xs.length; }
const r = [tag] as const; const key = 0;
function keep(s: TemplateStringsArray, _: number): TemplateStringsArray {return s;}
namespace N {
    declare const key: 0;
    export function read(n: number): number { return r[key]`a${n}b`; }
    export function call(n: number): number { return r[key](keep`a${0}b`, n); }
}
export function subject(n: number): number {try {return N.read(n & 1);} catch (e) {return e instanceof RangeError ? -1 : -2;}}
export function control(n: number): number {try {return r[key](keep`a${n}b`, n & 1);} catch (e) {return e instanceof RangeError ? -1 : -2;}}
export function subjectCall(n: number): number {
    try { return N.call(n & 1); }
    catch (e) { return e instanceof RangeError ? -1 : -2; }
}
