// expect: Object.setPrototypeOf
// Control: programs/a-refused-method-nothing-calls runs.
// `total` calls only `add`, but `describe` receives the object, and whatever
// holds an object can call any of its methods.
const Helpers = {
    add(left: number, right: number): number {
        return left + right;
    },
    detach(value: object): object {
        return Object.setPrototypeOf(value, null);
    },
};

function describe(helpers: object): string {
    return typeof helpers;
}

export function total(): string {
    return Helpers.add(1, 2) + describe(Helpers);
}
