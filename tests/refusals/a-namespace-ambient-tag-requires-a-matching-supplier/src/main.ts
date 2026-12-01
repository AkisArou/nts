// expect: a read of ambient `tag` declared as `(_pieces: TemplateStringsArray) => string` whose runtime supplier has type `number`
function other(_pieces: TemplateStringsArray): string { return "signature"; }
const tag: number = 44;
namespace Subject {
    declare const tag: typeof other;
    export function parenthesizedRead(): string { return (tag)`hello`; }
    export function bareTagRead(): string { return tag`hello`; }
}
export function parenthesized(): string { return Subject.parenthesizedRead(); }
export function bare(): string { return Subject.bareTagRead(); }
export function control(): string { return (other)`hello`; }
