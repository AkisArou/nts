const weights = {
  accept: 3, age: 1, allow: 2, authorization: 9,
  connection: 4, content: 8, cookie: 7, date: 1,
  etag: 5, expect: 2, expires: 3, forwarded: 6,
  from: 1, host: 9, link: 2, location: 6,
};

const keys =
  "host accept cookie date connection content authorization age location allow expect etag link expires from forwarded"
    .split(" ");

export function work(seed: number): number {
  let total = seed;
  for (let round = 0; round < 512; round++) {
    for (const key of keys) {
      // @ts-expect-error TS7053: each key comes from splitting input text.
      const weight: unknown = weights[key];
      if (typeof weight === "number") total = (total + weight * round) | 0;
    }
  }
  return total;
}

export const seed = 5;
