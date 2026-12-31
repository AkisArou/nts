import { slow } from "./slow.ts";

export const value = slow + (await Promise.resolve("!"));
