function count(...args: unknown[]): number {
    return args.length * 100 + (args[0] === undefined ? 1 : 0);
}

type Callback = (x?: unknown) => number;

export function omitted(): number {
    const handlers: Callback[] = [count];
    const bound = handlers[0].bind(undefined);
    return bound();
}

export function explicit(): number {
    const handlers: Callback[] = [count];
    const bound = handlers[0].bind(undefined);
    return bound(undefined);
}

export function unbound(): number {
    const handlers: Callback[] = [count];
    return handlers[0]();
}

class Item {}

export function referenceArguments(): number {
    const handlers: ((item?: Item) => number)[] = [count];
    const bound = handlers[0].bind(undefined);
    return bound() * 1000000 + bound(undefined) * 1000 + bound(new Item());
}

function fixed(value?: unknown): number {
    return value === undefined ? 7 : 8;
}

export function mixed(index: number): number {
    const handlers: Callback[] = [fixed, count];
    const bound = handlers[index & 1].bind(undefined);
    return bound() * 1000 + bound(undefined);
}

export function chained(): number {
    const handlers: ((first: unknown, second?: unknown, third?: unknown) => number)[] = [count];
    const first: (second: unknown, third?: unknown) => number = handlers[0].bind(undefined, undefined);
    const second = first.bind(undefined, 2);
    return second() * 1000 + second(undefined);
}

export function spread(): number {
    const handlers: ((x?: number) => number)[] = [count];
    const bound = handlers[0].bind(undefined);
    const args: [number] = [2];
    const present = bound(...args);
    args.pop();
    return present * 1000 + bound(...args);
}

function raises(...args: unknown[]): number {
    if (args.length === 0) throw 9;
    return count(...args);
}

export function raising(): number {
    const handlers: Callback[] = [raises];
    const bound = handlers[0].bind(undefined);
    try {
        return bound();
    } catch (reason) {
        return typeof reason === "number" ? reason * 1000 + bound(undefined) : -1;
    }
}
