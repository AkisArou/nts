export function run(n: number): number { const obj = { get value(): number { void 2; return 7; } }; return obj.value; }
