// Control: typed-array-reads-observe-undefined-control.

function view(): Uint8Array {
    return Uint8Array.of(0, 37);
}

export function fallback(index: number): number {
    return view()[index] ?? -1;
}

export function equal(index: number): number {
    return view()[index] === undefined ? 1 : 0;
}

export function concise(index: number): string {
    const read = (): unknown => (view()[index]);
    return String(read());
}

export function conciseOptional(index: number): number {
    const read = (): number | undefined => view()[index];
    return read() ?? -1;
}

export function contextual(index: number): number {
    const read: () => number | undefined = () => view()[index];
    return read() ?? -1;
}

export function contextualBlock(index: number): string {
    const read: () => unknown = () => {
        const values = view();
        if (index < 0) return 17;
        return values[index];
    };
    return String(read());
}

export function local(index: number): number {
    const read: number | undefined = view()[index];
    return read ?? -1;
}

export function changingLocal(index: number): number {
    let read: number | undefined = view()[index];
    if (read !== undefined) read += 1;
    return read ?? -1;
}

export function narrowed(index: number): number {
    const read: number | undefined = view()[index];
    return read === undefined ? -1 : read + 1;
}

export function captured(index: number): string {
    const read: number | undefined = view()[index];
    const show = (): string => String(read);
    return show();
}

export function late(index: number): number {
    var read: number | undefined;
    if (index >= 0) read = view()[index];
    return read ?? -1;
}

export function lazy(index: number): number {
    const values = view();
    return index < 0 ? -1 : values[index] ?? -2;
}

export function walk(shrink: boolean): string {
    const buffer = new ArrayBuffer(3, { maxByteLength: 3 });
    const values = new Uint8Array(buffer);
    values[0] = 4;
    values[1] = 9;
    values[2] = 7;
    let seen = "";
    values.forEach((value, index) => {
        if (shrink && index === 0) buffer.resize(1);
        seen += value === undefined ? "missing," : String(value) + ",";
    });
    return seen;
}

export function backwards(detach: boolean): number {
    const buffer = new ArrayBuffer(3);
    const values = new Uint8Array(buffer);
    values[2] = 7;
    return values.findLastIndex((value, index) => {
        if (detach && index === 2) buffer.transfer();
        return value === undefined;
    });
}

export function mapWithResize(shrink: boolean): string {
    const buffer = new ArrayBuffer(16, { maxByteLength: 16 });
    const values = new Float64Array(buffer);
    values[0] = 4;
    values[1] = 9;
    const mapped = values.map((value, index) => {
        if (shrink && index === 0) buffer.resize(8);
        return value;
    });
    return mapped.join();
}

export function fractional(): number {
    const values = new Float32Array(2);
    values[0] = 1.1;
    values[1] = -2.3;
    return values[0] + values[1];
}


export function recoveredByteOffset(shrink: boolean): string {
    const buffer = new ArrayBuffer(8, { maxByteLength: 8 });
    const tracking = new Uint16Array(buffer, 2);
    const fixed = new Uint16Array(buffer, 2, 1);
    const initial = `${tracking.byteOffset},${fixed.byteOffset}`;
    if (shrink) buffer.resize(1);
    const during = `${tracking.byteOffset},${fixed.byteOffset}`;
    buffer.resize(8);
    return `${initial};${during};${tracking.byteOffset},${fixed.byteOffset}`;
}

export function capturedWalk(shrink: boolean): string {
    const buffer = new ArrayBuffer(2, { maxByteLength: 2 });
    const values = new Uint8Array(buffer);
    values[0] = 3;
    values[1] = 5;
    let seen = "";
    values.forEach((value, index) => {
        if (shrink && index === 0) buffer.resize(1);
        const read = () => String(value);
        seen += read() + ",";
    });
    return seen;
}

export function capturedReduction(shrink: boolean): string {
    const buffer = new ArrayBuffer(2, { maxByteLength: 2 });
    const values = new Uint8Array(buffer);
    values[0] = 3;
    values[1] = 5;
    let seen = "";
    values.reduce((total, value, index) => {
        if (shrink && index === 0) buffer.resize(1);
        const read = () => `${total}:` + String(value);
        seen += read() + ",";
        return total + 1;
    }, 0);
    return seen;
}

function readOptional(values: Uint8Array | null | undefined, buffer: ArrayBuffer, shrink: boolean): string {
    let seen = "";
    values?.forEach((value, index) => {
        if (shrink && index === 0) buffer.resize(1);
        const read = () => String(value);
        seen += read() + ",";
    });
    return seen;
}

export function capturedOptional(shrink: boolean): string {
    const buffer = new ArrayBuffer(2, { maxByteLength: 2 });
    const values = new Uint8Array(buffer);
    values[0] = 3;
    values[1] = 5;
    return readOptional(values, buffer, shrink) + "/"
        + readOptional(null, buffer, shrink) + "/" + readOptional(undefined, buffer, shrink);
}

export function interpolatedWalk(shrink: boolean, capture: boolean): string {
    const buffer = new ArrayBuffer(2, { maxByteLength: 2 });
    const values = new Uint8Array(buffer);
    values[0] = 3;
    values[1] = 5;
    let seen = "";
    values.forEach((value, index) => {
        if (shrink && index === 0) buffer.resize(1);
        if (capture) {
            const read = () => `${value}`;
            seen += read() + ",";
        } else {
            seen += `${value}` + ",";
        }
    });
    return seen;
}

function readGenericView<T extends Uint8Array | undefined>(views: Map<string, T>, index: number): string {
    const stored: unknown = views.get("key")!;
    if (stored === undefined) return "no view";
    const view = stored as Uint8Array;
    const value: unknown = view[index];
    return `${value}`;
}

export function genericView(missingView: boolean, missingIndex: boolean): string {
    const views = new Map<string, Uint8Array | undefined>();
    if (!missingView) views.set("key", new Uint8Array([3]));
    return readGenericView(views, missingIndex ? 7 : 0);
}
