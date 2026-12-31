// Callbacks that run while the module waits read bindings whose declarations it
// has not reached: a `let`, a `const` or a class throws the `ReferenceError`
// node throws, and a `var` is `undefined`. After the declaration they answer.
//
// The control is each binding's own later read, which finds its value.

function read(): string { return later + typeof Declared; }
function attempt(at: string): void {
  try { console.log("read", at, read()); } catch (error) { console.log("read", at, String(error)); }
}
const use = () => {
  try { console.log("use", String(hoisted), counter); } catch (error) { console.log("use", String(error)); }
};

attempt("at once");
use();
setTimeout(() => attempt("in a timer"), 0);
Promise.resolve().then(() => attempt("in a job")).then(use);
await new Promise<void>((resolve) => { setTimeout(() => resolve(), 5); });
attempt("resumed");
use();
const later: string = await Promise.resolve("later ");
attempt("with one declared");
class Declared {}
attempt("with both declared");
var hoisted = "hoisted";
let counter = 0;
use();
counter = await Promise.resolve(3);
use();

export {};
