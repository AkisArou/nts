// `main` and `middle` import each other and `middle` waits. `leaf` imports
// `middle` from inside the cycle, so it does not wait for it, as in node: what
// it reads of the cycle is still in its dead zone, and says so.
//
// The control is `module-cycle-late`: a cycle whose modules never wait.

import { middle } from "./middle.ts";

console.log("main", middle);
export const top = "top";
await 0;
console.log("main 2");
