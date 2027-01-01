// Node reports '0,1' as the keys of the mismatching value.
function isDictionary(_value: unknown): _value is Record<string, unknown> { return true; }
function observed(value: unknown): string {
    return isDictionary(value) ? typeof value : "no";
}
function read(value: unknown): string {
    if (!isDictionary(value)) return "no";
    return Object.keys(value).join() + ":" + String(value.x);
}
const good: Record<string, unknown> = { x: 1 };
const other = [1, 2];
console.log(observed(other));
console.log(read(good));
console.log(read(other));
