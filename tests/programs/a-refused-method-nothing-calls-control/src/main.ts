// `a-refused-method-nothing-calls` without the methods that are refused.
function named(key: string): string {
    console.log("key", key);
    return key;
}

const Helpers = {
    calls: 0,
    add(left: number, right: number = 1): number {
        this.calls++;
        return left + right;
    },
    twice(value: number): number {
        return this.add(value, value);
    },
    all(values: number[]): number[] {
        return values.map((value) => this.twice(value));
    },
    get total(): number {
        return this.calls;
    },
    set total(value: number) {
        this.calls = value;
    },
    last: named("last"),
};

const Keyed = {
    [named("first")]: 1,
    [named("second")]: 2,
};

console.log(Helpers.add(1, 2), Helpers.add(1), Helpers.twice(4));
console.log(Helpers.all([1, 2, 3]).join());
Helpers.total += 10;
console.log(Helpers.total, Helpers["calls"], Helpers?.last);
console.log(Object.keys(Keyed).join());
