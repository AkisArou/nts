export default function supplier(n: number): number { return n + 4; }
namespace Subject {
    declare function supplier(n: number): number;
    export function read(n: number): number { return supplier(n); }
}
export function arm() { return Subject.read(6); }
export function control() { return supplier(6); }
