class Box {
    text: string;
    count = 0;
    ready = false;

    constructor(text: string) {
        this.text = text;
    }
}

function box(n: number): Box | undefined {
    return n === 0 ? undefined : new Box("box");
}

function callback(n: number): (() => string) | undefined {
    return n === 0 ? undefined : () => "call " + n;
}

function items(n: number): number[] | undefined {
    return n === 0 ? undefined : n === 1 ? [] : [n];
}

function text(n: number): string | undefined {
    return n === 0 ? undefined : n === 1 ? "" : "text";
}

function cases(n: number): void {
    const b = box(n);
    console.log("object", b && b.text, b && b.count, b && b.ready);
    console.log("conditional", b ? b.text : b);
    console.log("tested", b !== undefined ? b.text : b, b === undefined ? b : b.text);
    const f = callback(n);
    console.log("function", f && f());
    const a = items(n);
    console.log("array", a && a.length, a && "array");
    const s = text(n);
    console.log("string", s && s.length, s || "fallback", s ?? "fallback");
    console.log("defaults", (b || new Box("default")).text, (b ?? new Box("default")).text,
        (f || (() => "default"))(), (f ?? (() => "default"))(),
        (a || [10]).length, (a ?? [10]).length);
}

for (const n of [0, 1, 2]) {
    cases(n);
}
