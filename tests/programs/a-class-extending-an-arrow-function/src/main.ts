// The program is `case.js`: unchecked JavaScript, as test262 is. See its header.
export { definitions } from "./case.js";

export function typedHeritage(n: number): string {
  try {
    // @ts-expect-error An arrow is not a constructor.
    class C extends ((x: number): number => x) {}
    return "defined " + n;
  } catch (e) {
    return String(e) + " | " + n;
  }
}
