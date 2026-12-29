// `Promise.all` over a few values of different types, destructured: how an
// async function waits for a user, its settings and a count at once. The
// result is a tuple the program builds from the promises' own payloads.

interface User {
  readonly id: number;
  readonly name: string;
}

async function user(id: number): Promise<User> {
  return { id, name: "user" + (id & 7) };
}

async function title(id: number): Promise<string> {
  return (id & 1) === 0 ? "even" : "odd";
}

async function count(id: number): Promise<number> {
  return id & 63;
}

export async function work(seed: number): Promise<number> {
  let total = 0;
  for (let round = 0; round < 512; round++) {
    const id = (round + seed) | 0;
    const [owner, text, items] = await Promise.all([user(id), title(id), count(id)]);
    total = (total + owner.id + owner.name.length + text.length + items) | 0;
  }
  return total;
}

export const seed = 5;
