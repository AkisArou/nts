// The getter reads its receiver directly, leaving no capture or cycle.
let published: unknown = null;

export function work(n: number): number {
  let self: { marker: number };
  const literal = {
    marker: n,
    get read(): number {
      return this.marker;
    },
  };
  self = literal;
  published = literal;
  const answer = published === literal ? literal.read : -1;
  published = null;
  return answer;
}
