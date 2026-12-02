let seen = 0;
function key(): "tag" { seen++; return "tag"; }
namespace Outer {
    export namespace Actual {
        export function tag(chunks: TemplateStringsArray): number {
            return seen * 10 + chunks.length;
        }
    }
}
export function bracket(): number {
    seen = 0;
    return Outer.Actual[key()]`hello`;
}
export function direct(): number {
    seen = 0;
    key();
    return Outer.Actual.tag`hello`;
}
