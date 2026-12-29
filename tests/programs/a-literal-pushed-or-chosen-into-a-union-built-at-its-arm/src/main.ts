// An object literal passed to a rest parameter (`push`), or written in either
// branch of a conditional or in parentheses, is built at the union arm its
// discriminant selects, as one written into a declaration is. Built at its own
// type, it is a second layout of that arm, which the narrowing to the arm
// reads as the arm's. The control declares each literal at its union first.
// The pushed step also builds the `block` arm, so every arm is made.

type Expr = { kind: "lit"; value: number } | { kind: "block"; stmt: Stmt };
type Stmt = { kind: "emit"; expr: Expr } | { kind: "seq"; steps: Stmt[] };

function values(e: Expr): number[] {
  if (e.kind === "lit") return [e.value];
  return fromStmt(e.stmt);
}

function fromStmt(s: Stmt): number[] {
  if (s.kind === "emit") return values(s.expr);
  const out: number[] = [];
  for (const step of s.steps) out.push(...fromStmt(step));
  return out;
}

function spell(xs: number[]): string {
  let text = "";
  for (const x of xs) text += (Object.is(x, -0) ? "-0" : String(x)) + ";";
  return text;
}

/** A literal pushed: each argument fills one element of the rest array. */
export function pushed(seed: number): string {
  const steps: Stmt[] = [];
  steps.push(
    { kind: "emit", expr: { kind: "lit", value: seed } },
    { kind: "emit", expr: { kind: "block", stmt: { kind: "emit", expr: { kind: "lit", value: -seed } } } },
    { kind: "seq", steps: [] },
  );
  return spell(fromStmt({ kind: "seq", steps }));
}

/** A literal in either branch of a conditional, and in parentheses. */
export function chosen(seed: number): string {
  const stmt: Stmt = seed > 1 ? { kind: "emit", expr: ({ kind: "lit", value: seed }) } : { kind: "seq", steps: [] };
  return spell(fromStmt(stmt));
}

export function pushedControl(seed: number): string {
  const steps: Stmt[] = [];
  const lit: Expr = { kind: "lit", value: seed };
  const one: Stmt = { kind: "emit", expr: lit };
  const none: Stmt[] = [];
  const two: Stmt = { kind: "seq", steps: none };
  const inner: Expr = { kind: "lit", value: -seed };
  const innerStmt: Stmt = { kind: "emit", expr: inner };
  const block: Expr = { kind: "block", stmt: innerStmt };
  const three: Stmt = { kind: "emit", expr: block };
  steps.push(one, three, two);
  const stmt: Stmt = { kind: "seq", steps };
  return spell(fromStmt(stmt));
}

export function chosenControl(seed: number): string {
  const lit: Expr = { kind: "lit", value: seed };
  const one: Stmt = { kind: "emit", expr: lit };
  const none: Stmt[] = [];
  const two: Stmt = { kind: "seq", steps: none };
  const stmt: Stmt = seed > 1 ? one : two;
  return spell(fromStmt(stmt));
}
