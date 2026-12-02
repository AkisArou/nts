// A tuple spread or apply into a fixed target reads the tuple's live length:
// `pop` empties `[string | undefined]`, so the target's one position is
// missing and its default applies. The control keeps the element.
function target(value: string = "missing"): number { return value.length; }

function spread(pop: boolean): number {
    const callback = target as (value: string | undefined) => number;
    const args: [string | undefined] = ["abc"];
    if (pop) args.pop();
    return callback(...args);
}

function apply(pop: boolean): number {
    const callback = target as (value: string | undefined) => number;
    const args: [string | undefined] = ["abc"];
    if (pop) args.pop();
    return callback.apply(undefined, args);
}

export function drive(): number {
    return spread(true) * 1000 + apply(true);
}

export function control(): number {
    return spread(false) * 1000 + apply(false);
}
