// Reading and writing a field by a key only the run knows: moves counted by
// direction, and header lines weighed and tallied by their name. Half of the
// keys are literals of the program, half are cut out of a text as it is parsed.

type Direction = "north" | "south" | "east" | "west";

interface Weights {
  accept: number;
  age: number;
  allow: number;
  authorization: number;
  connection: number;
  content: number;
  cookie: number;
  date: number;
  etag: number;
  expect: number;
  expires: number;
  forwarded: number;
  from: number;
  host: number;
  link: number;
  location: number;
  method: number;
  origin: number;
  path: number;
  pragma: number;
  range: number;
  referer: number;
  retry: number;
  server: number;
  te: number;
  trailer: number;
  upgrade: number;
  vary: number;
  via: number;
  warning: number;
}

const steps: Record<Direction, number> = { north: 1, south: -1, east: 64, west: -64 };

const weights: Weights = {
  accept: 3, age: 1, allow: 2, authorization: 9, connection: 4, content: 8, cookie: 7, date: 1,
  etag: 5, expect: 2, expires: 3, forwarded: 6, from: 1, host: 9, link: 2, location: 6, method: 9,
  origin: 5, path: 9, pragma: 1, range: 4, referer: 3, retry: 2, server: 1, te: 1, trailer: 2,
  upgrade: 4, vary: 3, via: 2, warning: 1,
};

const turns: readonly Direction[] = ["north", "east", "south", "south", "west", "north", "east", "west"];
const parsedTurns = "west north north east south west east south".split(" ") as Direction[];

const sent: readonly (keyof Weights)[] = [
  "host", "accept", "cookie", "referer", "origin", "connection", "content", "authorization",
  "path", "method", "vary", "etag", "via", "te", "upgrade", "range",
];
const parsedSent =
  "date server etag vary expires location link trailer warning pragma age allow retry from expect forwarded"
    .split(" ") as (keyof Weights)[];

function walk(path: readonly Direction[], visits: Record<Direction, number>): number {
  let at = 0;
  for (const turn of path) {
    at = (at + steps[turn]) | 0;
    visits[turn] += 1;
  }
  return at;
}

function weigh(names: readonly (keyof Weights)[], round: number): number {
  let total = 0;
  for (const name of names) total = (total + weights[name] * round) | 0;
  return total;
}

export function work(seed: number): number {
  const visits: Record<Direction, number> = { north: 0, south: 0, east: 0, west: 0 };
  let total = seed;
  for (let round = 0; round < 512; round++) {
    total = (total + walk(turns, visits) + walk(parsedTurns, visits)) | 0;
    total = (total + weigh(sent, round) + weigh(parsedSent, round)) | 0;
  }
  return (total + visits.north * 3 + visits.south * 5 + visits.east * 7 + visits.west * 11) | 0;
}

export const seed = 5;
