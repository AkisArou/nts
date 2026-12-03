import { arm as ambient, control as direct } from "./provider.js";
export function arm() { return ambient(); }
export function control() { return direct(); }
