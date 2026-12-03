function keepTemplate(parts: TemplateStringsArray): TemplateStringsArray { return parts; }
function template(): TemplateStringsArray { return keepTemplate`x`; }

function tag(_s: TemplateStringsArray): number { return 7; }
interface ControlReceiver {
    value: number;
    method: (this: ControlReceiver) => number;
}
function method(this: ControlReceiver): number { return this.value; }
const controlReceiver: ControlReceiver = { value: 17, method };
const receiver: [typeof tag] = [tag]; const key = 0;
namespace Subject {
    declare const key: 0;
    export function read(): number { return receiver[key]`x`; }
    export function call(): number { return receiver[key](template()); }
}
export function subject(): number { return Subject.read(); }
export function control(): number { return receiver[0]`x`; }
export function ordinaryThis(): number { return controlReceiver.method(); }
export function callSubject(): number { return Subject.call(); }
export function callControl(): number { return receiver[0](template()); }
