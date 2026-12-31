// The default expression runs, and the module waits for it, before the print.
// Control: `synchronous.ts`, the same export without `await`.
import "./synchronous.ts";

function value(): number {
    console.log(41);
    return 7;
}

export default await value();
console.log(42);
