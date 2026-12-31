import { one, side } from "./names.ts";

console.log("left", one + side);
export const both = one + side + (await Promise.resolve("!"));
await 0;
console.log("left 2");

export const left = "l";
