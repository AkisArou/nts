// `toLocaleLowerCase("tr")` and `toLocaleUpperCase("tr")` over Turkish text:
// the locale rules that pair `i` with `İ` and `I` with `ı`, in text that is
// mostly the default mapping. Node hands these to ICU.
//
// No C++ column: as `case-convert` says, the honest C++ program here is ICU,
// not a reference. Java's Turkish conversion agrees with JavaScript's over this
// text.
//
// The inputs vary per round, as in `case-convert`, for its reason.

const BASE = "Isparta İzmir Diyarbakır ılık iğne ŞIŞLI çiçek Kırıkkale ";

export function convert(seed: number): number {
  const base = BASE + String(seed | 0);
  const inputs: string[] = [];
  for (let i = 0; i < 16; i++) {
    inputs.push(base + String(i));
  }

  let total = 0;
  for (let round = 0; round < 64; round++) {
    const s = inputs[round % 16]!;
    const lower = s.toLocaleLowerCase("tr");
    const upper = s.toLocaleUpperCase("tr");
    total = (total + lower.length + upper.length) | 0;
    total = (total + lower.charCodeAt(0) + upper.charCodeAt(6)) | 0;
  }
  return total;
}

/** The input the harness calls `convert` with (see `case-convert`). */
export const seed = 3;
