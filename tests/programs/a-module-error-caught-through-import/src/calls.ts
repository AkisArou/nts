function check(n: number): number { if (n > 1) throw new RangeError("too " + n); return n; }

console.log("calls", check(1));
await 0;
console.log("calls", check(2));
console.log("not reached");

export {};
