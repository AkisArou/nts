// expect: a read of ambient `key` declared as `"tag"` whose runtime supplier has type `number`
namespace Actual {
    export function tag(chunks: TemplateStringsArray): string { return chunks[0]; }
}
type Supplier = typeof Actual;
const key: number = 4;
namespace Inside {
    declare const Actual: Supplier;
    declare const key: "tag";
    export function subject(): string { return Actual[key]`hello`; }
}
export function arm(): string { return Inside.subject(); }
export function control(): string { return Actual.tag`hello`; }
