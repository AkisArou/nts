const slot: unique symbol = Symbol("slot");
class C { [slot](s: TemplateStringsArray): number { return s.length + 7; } slot(s: TemplateStringsArray): number { return s.length + 41; } }
const obj = new C();
type Slot = typeof slot;
function keep(s: TemplateStringsArray): TemplateStringsArray {return s;}
namespace N {
    declare const slot: Slot;
    export function read(): number { return obj[slot]`a`; }
    export function call(): number { return obj[slot](keep`a`); }
}
export function subject(): number {return N.read();}
export function plainTag(): number {return obj[slot]`a`;}
export function control(): number {return obj[slot](keep`a`);}
export function publicControl(): number {return obj.slot(keep`a`);}
export function subjectCall(): number { return N.call(); }
