// `toLocaleUpperCase("el")` over Greek text: uppercase drops the accents, adds
// the dialytika an accent stood for (`μαΐου`, `Μάιος`), and keeps the accent of
// the lone word `ή`. Node hands this to ICU.
//
// No C++ column, as in `locale-case-turkish`, and no Java one: the JDK has no
// Greek uppercase of its own and keeps the accents.
//
// The inputs vary per round, as in `case-convert`, for its reason.

const BASE = "Σοφία ή Σχολείο αστέρι μέση Μάιος μαΐου κήπος φωτιά ";

export function convert(seed: number): number {
  const base = BASE + String(seed | 0);
  const inputs: string[] = [];
  for (let i = 0; i < 16; i++) {
    inputs.push(base + String(i));
  }

  let total = 0;
  for (let round = 0; round < 64; round++) {
    const upper = inputs[round % 16]!.toLocaleUpperCase("el");
    total = (total + upper.length) | 0;
    total = (total + upper.charCodeAt(3) + upper.charCodeAt(6)) | 0;
  }
  return total;
}

/** The input the harness calls `convert` with (see `case-convert`). */
export const seed = 3;
