// Node's overload returns a Timeout even when its caller discards it.
// React's native error reporting uses the same bare-call form.
function report(error: unknown): void {
  setTimeout(() => {
    throw error;
  });
}

let log = "start";
setTimeout(() => {
  if (log !== "set") throw new Error(log);
  console.log(log);
});
log = "set";
if (log === "never") report(new Error("x"));
