// Two modules that wait and one that does not, imported by the same module, and
// a chain and a diamond of importers above them. The two interleave with each
// other and with the jobs the third queued; a module runs in the turn the last
// one it waits for finishes, in the order they were reached.
//
// The control is `a-module-chain-that-never-waits`, the same graph without an
// `await`: it runs in one turn, before any job.

import { one } from "./one.ts";
import { plain } from "./plain.ts";
import { two } from "./two.ts";
import { both, left } from "./left.ts";
import { right } from "./right.ts";
import * as again from "./one.ts";

console.log("main", one + plain + two, both, left, right, again.one);

export {};
