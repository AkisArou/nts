class IndexedItem {
    score: number;
    constructor(score: number) {
        this.score = score;
    }
}

function scalars(i: number): void {
    const numbers: number[] = [0, NaN, 7];
    const flags: boolean[] = [false, true, true];
    const words: string[] = ["", "second", "third"];

    console.log("number", !numbers[i], numbers[i] ? 1 : 0,
        numbers[i] === undefined, null == numbers[i], typeof numbers[i], numbers[i] ?? 9);
    console.log("boolean", !flags[i], flags[i] ? 1 : 0,
        flags[i] === undefined, flags[i] == null, typeof flags[i], flags[i] ?? true);
    if (flags[i]) console.log("boolean branch", i);
    console.log("string", !words[i], words[i] ? 1 : 0,
        undefined === words[i], words[i] == null, typeof words[i], words[i] ?? "missing");
}

function references(i: number): void {
    const items: IndexedItem[] = [new IndexedItem(0), new IndexedItem(1), new IndexedItem(2)];
    const rows: number[][] = [[0], [1], [2]];
    const nullable: (IndexedItem | null)[] = [null, new IndexedItem(1), new IndexedItem(2)];

    console.log("object", !items[i], items[i] ? 1 : 0,
        items[i] === undefined, items[i] == null, typeof items[i], items[i]?.score ?? -1);
    console.log("array", !rows[i], rows[i] ? 1 : 0,
        rows[i] === undefined, rows[i] == null, typeof rows[i], rows[i]?.length ?? -1);
    console.log("stored null", !nullable[i], nullable[i] === undefined,
        nullable[i] == null, typeof nullable[i], nullable[i]?.score ?? -1);
    if (rows[i] && rows[i][0]) console.log("row starts truthy");
}

function localRead(values: number[], i: number): void {
    const value = values[i];
    if (value) {
        const saved = () => value;
        console.log("present binding", saved());
    } else {
        console.log("false binding", value === undefined, typeof value, !value);
    }
}

function logical(values: number[], i: number): void {
    const and: unknown = values[i] && 13;
    const or: unknown = values[i] || 17;
    console.log("logical", String(and), String(or), (values[i] || false) ? 1 : 0,
        (values[i] && true) ? 1 : 0);
}

function widenedFallback(values: number[], i: number): unknown {
    return values[i] ?? 9;
}

function widenedAnd(values: number[], i: number): unknown {
    return values[i] && 13;
}

function widenedReads(): void {
    const values: number[] = [1, 2, 3];
    const wider: unknown[] = values;
    wider[1] = "present";
    wider[2] = undefined;
    wider.length = 5;
    wider[4] = "";
    for (let i = 0; i <= values.length; ++i) {
        let truth = false;
        if (values[i]) truth = true;
        console.log("widened", typeof values[i], values[i] === undefined, truth,
            String(widenedFallback(values, i)), String(widenedAnd(values, i)));
    }
}

function optionalResult(items: IndexedItem[], i: number): unknown {
    return items[i]?.score;
}

function shrink(i: number): void {
    const items: IndexedItem[] = [new IndexedItem(4), new IndexedItem(5), new IndexedItem(6), new IndexedItem(7)];
    const saved = items[i];
    if (saved) {
        items.length = 3;
        console.log("shrink", saved.score, items[i]?.score ?? -1);
    }
}

function otherStorage(i: number): void {
    const view = new Float64Array([0, NaN, 7]);
    const text = "a𐌰";
    console.log("view", !view[i], view[i] === undefined, typeof view[i], view[i] ?? 9);
    console.log("code unit", !text[i], text[i] === undefined, typeof text[i],
        (text[i] ?? "?").charCodeAt(0));
}

function effects(i: number): void {
    let count = 0;
    function receiver(): number[] {
        ++count;
        return [0, 5, 6];
    }
    function key(): number {
        ++count;
        return i;
    }
    let fallbacks = 0;
    const value = receiver()[key()] ?? ++fallbacks;
    console.log("effects", value, count, fallbacks);
}

function initialize(values: number[]): void {
    // The lookup itself asks whether initialization is needed.
    values[0] || values.push(7);
    console.log("initialization", values[0]);
}

function scan(values: number[], limit: number): number {
    let i = 0;
    while (i < limit && values[i]) ++i;
    return i;
}

function scanInBounds(values: number[]): number {
    let i = 0;
    const limit = values.length;
    while (i < limit && values[i]) ++i;
    return i;
}

const values: number[] = [0, NaN, 7];
// Calls at 0, 1 and 2 control the same reads at negative, fractional,
// non-finite and past-the-end indices.
for (const i of [-1, 0, 1, 2, 3, 0.5, NaN]) {
    scalars(i);
    references(i);
    localRead(values, i);
    logical(values, i);
    otherStorage(i);
    effects(i);
    console.log("optional value", String(optionalResult([new IndexedItem(4), new IndexedItem(5), new IndexedItem(6)], i)));
    shrink(i);
}
console.log("loop", scan([1, 2], 3), scan([1, 0], 2), scanInBounds([1, 2]));
initialize([]);
initialize([7]);
widenedReads();
