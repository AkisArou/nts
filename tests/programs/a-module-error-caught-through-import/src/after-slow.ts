import { slow } from "./slow.ts";

console.log("after", slow);
const present: number[] = [1];
if (present.length > 0) throw new TypeError("after " + slow);
