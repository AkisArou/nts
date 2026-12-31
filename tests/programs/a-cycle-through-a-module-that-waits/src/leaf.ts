import { middle, readsTop } from "./middle.ts";

const read = (what: () => string): string => {
  try { return what(); } catch (error) { return String(error); }
};
console.log("leaf", read(readsTop), read(() => middle));

export {};
