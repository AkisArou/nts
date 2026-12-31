// expect: Object.setPrototypeOf
// Control: programs/a-refused-method-nothing-calls runs.
const Helpers = {
    add(left: number, right: number): number {
        return left + right;
    },
    detach(value: object): object {
        return Object.setPrototypeOf(value, null);
    },
};

export function total(): number {
    return Helpers.add(1, 2);
}

export function detached(): object {
    return Helpers.detach({});
}
