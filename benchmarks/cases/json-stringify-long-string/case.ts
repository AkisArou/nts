// One large field whose text is already JSON-clean. Return the ordinary
// string from its writer before sampling it in the workload.
const document = { value: "x".repeat(1 << 20) };

function stringify(): string {
  return JSON.stringify(document);
}

export function work(seed: number): number {
  const text = stringify();
  return text.length + text.charCodeAt(seed & 7) + text.charCodeAt(text.length - 1);
}

export const seed = 1;
