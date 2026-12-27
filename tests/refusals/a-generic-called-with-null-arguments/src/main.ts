// expect: NTS1001 `null` or `undefined` where what it stands in for is not a reference
//
// **A generic function called with `null` for its type-parameter arguments.**
// `renderWith<P, S>` is called twice: from `renderLabelled` with an object and
// a number, which compiles, and from `renderStatus` with `null` and `null`, so
// `P` and `S` are `null`, a type with no representation. The `null` argument
// is refused where it is written, and `renderStatus` with it. The program
// prints nothing; node prints `a1 pending`.
//
// **The refusal used to have no root.** The `as string` around the call
// leaked its expectation into the arguments, so each `null` was lowered as a
// null string; the copy `renderWith<null, null>` was then refused for a
// `null`-typed parameter without recording why, and `renderStatus` blamed
// `renderWith` with no refusal of its own. A call no longer passes its
// expectation to its arguments (#1817), so the refusal now names its root.
//
// **Control**, measured and not kept in this file: the same call with
// `undefined, undefined`, a one-line difference. It compiles with nothing
// refused and prints node's line, as does `"x", "y"`.
//
// **Found by the React lane.** ReactFiberHooks.ts:861 is this call:
// `renderTransitionAwareHostComponentWithHooks` calls
// `renderWithHooks(current, workInProgress, TransitionAwareHostComponent,
// null, null, lanes)`, whose `Props` and `SecondArg` are then `null`, while
// beginWork's other two calls instantiate it with a props record. With the
// LazyComponent, `Array.isArray`, component-name and readContext roots stood
// in for (scratch only), it is where the GTK counter's chain from `main`
// stops: beginWork -> updateHostComponent -> this. Its `@raises` copy's
// cascade names no cause at all ("calls `renderWithHooks@raises`, which
// nothing in this program defines").
type Render<P, S> = (props: P, second: S) => unknown;

function renderWith<P, S>(component: Render<P, S>, props: P, second: S): unknown {
  return component(props, second);
}

function Labelled(props: { label: string }, second: number): string {
  return props.label + String(second);
}

function Status(): string {
  return "pending";
}

function renderLabelled(): string {
  return renderWith(Labelled, { label: "a" }, 1) as string;
}

function renderStatus(): string {
  return renderWith(Status, null, null) as string;
}

console.log(renderLabelled() + " " + renderStatus());
