// The control of `modules-that-wait-run-beside-their-siblings`: the same graph
// with no `await` at module scope. Every module runs in one straight call, so
// each line comes before the first job.

import { one } from "./one.ts";
import { plain } from "./plain.ts";
import { two } from "./two.ts";
import { both, left } from "./left.ts";
import { right } from "./right.ts";
import * as again from "./one.ts";

console.log("main", one + plain + two, both, left, right, again.one);

export {};
