// A closure body that returns a closure another function made. The returned
// closure is captured, so the body's builder never laid it out; its arrival
// at `Reader` must still be recorded as a closure for `Reader` to stay typed.
type Reader = (name: string) => number;

export function concise(which: boolean): () => unknown {
  const first: Reader = (name: string) => name.length;
  const second: Reader = (name: string) => name.length + 1;
  const reader = which ? first : second;
  if (reader("abc") === 0) return () => second;
  return () => reader;
}

export function block(which: boolean): () => unknown {
  const first: Reader = (name: string) => name.length * 2;
  const second: Reader = (name: string) => name.length * 3;
  const reader = which ? first : second;
  if (reader("abcd") === 0) {
    return () => {
      return second;
    };
  }
  return () => reader;
}
