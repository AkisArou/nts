// Nothing settles what two of these modules wait for: once the loop is empty
// the program ends with node's status 13, and the module importing them never
// ran. The timer runs, since the loop still had it.
//
// The control is `modules-that-wait-run-beside-their-siblings`, which settles
// and ends with 0.

import "./stuck.ts";
import "./loops.ts";
import "./done.ts";

console.log("not reached");
