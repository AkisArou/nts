import * as bindings from "./bindings.ts";
import { NO_IMPORTED_TASK as imported, publishedMutable, updatePublished } from "./bindings.ts";

export { work as arrayFill } from "./array-fill-subject.ts";
export { work as arrayFillLiteral } from "./array-fill-control.ts";
export { work as fieldStore } from "./field-store-subject.ts";
export { work as fieldStoreLiteral } from "./field-store-control.ts";
export * as nullBindings from "./bindings.ts";

const NO_TASK = (null);

class Task {
  identity: number;

  constructor(identity: number) {
    this.identity = identity;
  }
}

function identity(task: Task | null): number {
  return task === null ? 1 : task.identity;
}

export function argument(n: number): number {
  return identity(new Task(n)) + identity(NO_TASK);
}

export function argumentLiteral(n: number): number {
  return identity(new Task(n)) + identity(null);
}

export function elementStore(n: number): number {
  const tasks: (Task | null)[] = [new Task(n)];
  tasks[0] = NO_TASK;
  return identity(tasks[0]);
}

export function elementStoreLiteral(n: number): number {
  const tasks: (Task | null)[] = [new Task(n)];
  tasks[0] = null;
  return identity(tasks[0]);
}

function returned(n: number): Task | null {
  if (n > 0) return new Task(n);
  return NO_TASK;
}

function returnedLiteral(n: number): Task | null {
  if (n > 0) return new Task(n);
  return null;
}

export function result(n: number): number {
  return identity(returned(n));
}

export function resultLiteral(n: number): number {
  return identity(returnedLiteral(n));
}

export function importedArgument(n: number): number {
  return identity(new Task(n)) + identity(imported);
}

export function importedArgumentLiteral(n: number): number {
  return identity(new Task(n)) + identity(null);
}

export function namespaceArgument(n: number): number {
  return identity(new Task(n)) + identity(bindings.NO_IMPORTED_TASK);
}

export function namespaceArgumentLiteral(n: number): number {
  return identity(new Task(n)) + identity(null);
}

function compared(task: Task | null): boolean {
  return NO_TASK === task;
}

function comparedLiteral(task: Task | null): boolean {
  return null === task;
}

export function comparison(n: number): boolean {
  return compared(n > 0 ? new Task(n) : null);
}

export function comparisonLiteral(n: number): boolean {
  return comparedLiteral(n > 0 ? new Task(n) : null);
}

function readFuture(): unknown {
  return FUTURE;
}

let earlyResult = 0;
try {
  readFuture();
} catch (error) {
  earlyResult = error instanceof ReferenceError ? 1 : 2;
}
const FUTURE = null;

export function readiness(n: number): number {
  return earlyResult * 10 + (readFuture() === null ? 1 : 0) + n;
}

let mutable: number | null = null;
var variable: number | null = null;
let calls = 0;
function computeNull(): unknown {
  calls += 1;
  return null;
}
const computed = computeNull();
const undefinedValue = undefined;
const reassigned = null;

export function immutableWrite(n: number): number {
  try {
    // @ts-expect-error -- assignment to an initialized const throws before storing
    reassigned = null;
  } catch (error) {
    return error instanceof TypeError && reassigned === null ? n + 1 : n + 2;
  }
  return n;
}

export function boundaries(n: number): number {
  mutable = n;
  variable = n + 1;
  updatePublished(n + 2);
  return (mutable ?? -1) + (variable ?? -1) + (publishedMutable ?? -1)
    + (computed === null ? calls : 0) + (undefinedValue === undefined ? 1 : 0);
}
