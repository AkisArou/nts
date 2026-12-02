function count(...args: unknown[]): number {
    return args.length * 100 + (args[0] === undefined ? 1 : 0);
}

type F = (x?: unknown) => number;

let observed = 0;
export function make(): F {
    const fs: F[] = [count];
    const b = fs[0].bind(undefined).bind(undefined);
    observed = b();
    return b;
}
export function drive(): number {
    make();
    return observed;
}

export function control(): number {
    return count(undefined);
}
