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
    console.log("object", b !== undefined ? b.text : undefined,
        b !== undefined ? b.count : undefined, b !== undefined ? b.ready : undefined);
    console.log("conditional", b !== undefined ? b.text : undefined);
    console.log("tested", b !== undefined ? b.text : undefined, b === undefined ? undefined : b.text);
    const f = callback(n);
    console.log("function", f !== undefined ? f() : undefined);
    const a = items(n);
    console.log("array", a !== undefined ? a.length : undefined,
        a !== undefined ? "array" : undefined);
    const s = text(n);
    console.log("string", s !== undefined ? (s === "" ? "" : s.length) : undefined,
        s !== undefined && s !== "" ? s : "fallback", s !== undefined ? s : "fallback");
    console.log("defaults", (b !== undefined ? b : new Box("default")).text,
        (b !== undefined ? b : new Box("default")).text,
        (f !== undefined ? f : () => "default")(), (f !== undefined ? f : () => "default")(),
        (a !== undefined ? a : [10]).length, (a !== undefined ? a : [10]).length);
}

for (const n of [0, 1, 2]) {
    cases(n);
}
