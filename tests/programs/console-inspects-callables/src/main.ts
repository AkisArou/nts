class Point {}

function named(): number { return 1; }

export function callables(n: number): number {
  const arrow = () => n;
  console.log(named, arrow, Point);
  console.log({ f: n > 0 ? named : arrow });
  return n;
}

export function callablesControl(n: number): number {
  console.log("[Function: named] [Function: arrow] [class Point]");
  console.log(n > 0 ? "{ f: [Function: named] }" : "{ f: [Function: arrow] }");
  return n;
}
