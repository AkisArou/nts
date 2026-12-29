// expect: `Outer`, a namespace is not supported by this lowering yet
namespace Outer {
    function hidden(chunks: TemplateStringsArray): number {
        return chunks.length;
    }

    export function visible(chunks: TemplateStringsArray): number {
        return hidden(chunks);
    }
}

function key(): "hidden" {
    return "hidden";
}

export function bracket(): number {
    return (Outer as unknown as { hidden: typeof Outer.visible })[key()]`hello`;
}
