// A module that throws after its `await` rejects the module importing it, which
// does not run, and the entry's rejection ends the program: status 1. What the
// other modules queued runs first; the timer it armed does not.
//
// The control is `a-module-error-caught-through-import`, where the same error
// reaches a handler.

import "./first.ts";
import "./throws.ts";

console.log("not reached");
