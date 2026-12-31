// `onEvent` declares its receiver, so passing it as a `Handler` takes an
// adapter that hands `this` over, and its body calls a module-scope function
// value that a static block stored. The pair changes only the call target:
// `workDirect` is the control, whose handler calls a declared function.

let invokeHandler!: (receiver: Receiver, n: number) => number;
class Receiver {
  value = 3;
  static { invokeHandler = (receiver, n) => receiver.value + n; }
}
function concreteHandler(receiver: Receiver, n: number): number { return receiver.value + n; }
type Handler = (this: Receiver, n: number) => number;
function onEvent(this: Receiver, n: number): number { return invokeHandler(this, n); }
function dispatch(handler: Handler, receiver: Receiver, n: number): number {
  return handler.call(receiver, n);
}
export function work(n: number): number { return dispatch(onEvent, new Receiver(), n); }

function onEventDirect(this: Receiver, n: number): number { return concreteHandler(this, n); }
export function workDirect(n: number): number { return dispatch(onEventDirect, new Receiver(), n); }
