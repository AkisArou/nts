import { arm as throughAlias, control as direct } from "./provider.js";
export function arm() { return throughAlias(); }
export function control() { return direct(); }
