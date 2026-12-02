type Callback = (value?: unknown) => number;

function count(...args: unknown[]): number {
    return args.length * 100 + (args[0] === undefined ? 1 : 0);
}

class Handler {
    method(...args: unknown[]): number {
        return count(...args);
    }

    get callback(): Callback {
        return count;
    }
}

export function methodValue(): number {
    const handler = new Handler();
    const callbacks: Callback[] = [handler.method];
    return callbacks[0]() * 1000 + callbacks[0](undefined);
}

export function accessorValue(): number {
    const handler = new Handler();
    const callbacks: Callback[] = [handler.callback];
    return callbacks[0]() * 1000 + callbacks[0](undefined);
}

export function capturingDefault(seed: number): number {
    function defaulted(pick: () => number = () => seed, ...args: unknown[]): number {
        return pick() + count(...args);
    }
    const callbacks: ((pick?: () => number, value?: unknown) => number)[] = [defaulted];
    return callbacks[0]() * 1000 + callbacks[0](undefined, undefined);
}

async function asyncRest(...args: unknown[]): Promise<number> {
    return count(...args);
}

export async function asyncEntry(): Promise<number> {
    const callbacks: ((value?: unknown) => Promise<number>)[] = [asyncRest];
    return (await callbacks[0]()) * 1000 + await callbacks[0](undefined);
}

function* generatorRest(...args: unknown[]): Generator<number, void, unknown> {
    yield count(...args);
}

export function generatorEntry(): number {
    const callbacks: ((value?: unknown) => Generator<number, void, unknown>)[] = [generatorRest];
    let sum = 0;
    for (const value of callbacks[0]()) sum += value * 1000;
    for (const value of callbacks[0](undefined)) sum += value;
    return sum;
}

export function comparator(): number {
    function compare(...args: number[]): number {
        return args.length === 2 ? args[0] - args[1] : 0;
    }
    const values = [3, 1, 2];
    const callbacks: ((a: number, b: number) => number)[] = [compare];
    return values.sort(callbacks[0])[0];
}

class Source {
    count = 0;
    closed = 0;
    return: () => any = (...args: unknown[]) => {
        this.closed = count(...args);
        return { value: 0, done: true };
    };

    [Symbol.iterator](): Source {
        return this;
    }

    next(): { value: number; done: boolean } {
        return { value: ++this.count, done: this.count > 2 };
    }
}

export function iteratorClose(): number {
    const source = new Source();
    for (const value of source) break;
    return source.closed;
}
