// The literal owns the getter's environment. Its cell in turn holds the
// literal. Publishing the literal forces the cycle to live on the heap.
let published: unknown = null;

export function work(n: number): number {
  let self: { marker: number };
  const literal = {
    marker: n,
    get read(): number {
      return self.marker;
    },
  };
  self = literal;
  published = literal;
  const answer = published === literal ? literal.read : -1;
  published = null;
  return answer;
}
