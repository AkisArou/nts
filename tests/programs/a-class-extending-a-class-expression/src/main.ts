// The program is `case.js`: unchecked JavaScript, as test262 is. See its header.
export { definitions } from "./case.js";

export function typedHeritage(n: number): string {
  try {
    class C extends (class {}) {}
    return "defined " + n;
  } catch (e) {
    return String(e) + " | " + n;
  }
}
