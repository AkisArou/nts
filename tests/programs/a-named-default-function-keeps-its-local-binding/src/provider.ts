export default function supplier(n: number): number { return n + 4; }
export function arm() {
    const call = supplier;
    return call(6);
}
export function control() { return supplier(6); }
