export function run(n: number): number { const obj = { get value(): number { void n; return 7; } }; return obj.value; }
