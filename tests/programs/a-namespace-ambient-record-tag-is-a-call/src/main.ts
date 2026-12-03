function keepTemplate(parts: TemplateStringsArray): TemplateStringsArray { return parts; }
function template(): TemplateStringsArray { return keepTemplate`x`; }

function tag(_s: TemplateStringsArray): number { return 7; }
const supplier = { tag };
type Supplier = typeof supplier;
const key = "tag";
namespace Subject {
    declare const supplier: Supplier;
    export function readDot(): number { return supplier.tag`x`; }
    export function readLiteral(): number { return supplier["tag"]`x`; }
    export function readComputed(): number { return supplier[key]`x`; }
    export function callDot(): number { return supplier.tag(template()); }
    export function callLiteral(): number { return supplier["tag"](template()); }
    export function callComputed(): number { return supplier[key](template()); }
}
export function subjectDot(): number { return Subject.readDot(); }
export function subjectLiteral(): number { return Subject.readLiteral(); }
export function subjectComputed(): number { return Subject.readComputed(); }
export function controlDot(): number { return supplier.tag`x`; }
export function controlLiteral(): number { return supplier["tag"]`x`; }
export function controlComputed(): number { return supplier[key]`x`; }
export function callSubjectDot(): number { return Subject.callDot(); }
export function callSubjectLiteral(): number { return Subject.callLiteral(); }
export function callSubjectComputed(): number { return Subject.callComputed(); }
export function callControlDot(): number { return supplier.tag(template()); }
export function callControlLiteral(): number { return supplier["tag"](template()); }
export function callControlComputed(): number { return supplier[key](template()); }
