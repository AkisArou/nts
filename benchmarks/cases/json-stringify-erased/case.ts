// `JSON.stringify` of values whose type is `unknown`: a message with a header
// and a few records, as a logger or a transport is handed one.
//
// The writer reads each value's tag and an object's layout, where
// `json-stringify-builtin` compiles a writer for the type the program states.
// Node and Bun walk the same objects' shapes.

interface Point {
  x: number;
  y: number;
}

interface Entry {
  id: string;
  at: Point;
  tags: string[];
  note: string | null;
}

function message(round: number): unknown {
  const entries: Entry[] = [];
  for (let i = 0; i < 16; i++) {
    entries.push({
      id: `entry-${i}`,
      at: { x: i * 1.5, y: round + i },
      tags: ["one", "two \"quoted\""],
      note: i % 3 === 0 ? null : "plain text of a usual length",
    });
  }
  return { kind: "batch", round, final: round % 2 === 0, entries };
}

const MESSAGES: unknown[] = [];
for (let round = 0; round < 8; round++) MESSAGES.push(message(round));

export function work(seed: number): number {
  let total = 0;
  for (let round = 0; round < 64; round++) {
    total = (total + JSON.stringify(MESSAGES[(round + seed) & 7]).length) | 0;
  }
  return total;
}

export const seed = 3;
