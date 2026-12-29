// Walking an object's own keys and entries, where some of its properties are
// optional: how a request is built from an options object.

interface Query {
  readonly page: number;
  readonly size: number;
  readonly sort?: string;
  readonly filter?: string;
}

function query(round: number): Query {
  if ((round & 3) === 0) return { page: round, size: 20 };
  if ((round & 1) === 0) return { page: round, size: 50, sort: "name" };
  return { page: round, size: 10, sort: "date", filter: "open" };
}

export function work(seed: number): number {
  let total = 0;
  for (let round = 0; round < 1024; round++) {
    const asked = query(round + seed);
    for (const key of Object.keys(asked)) total = (total + key.length) | 0;
    for (const [key, value] of Object.entries(asked)) {
      total = (total + (typeof value === "string" ? value.length : key.length)) | 0;
    }
  }
  return total;
}

export const seed = 5;
