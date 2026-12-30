// `JSON.parse` of the eight documents of `json-parse-typed`, whose answer is
// left `unknown`, and a walk over all of it that tells each value apart.
//
// `json-parse-typed` compiles a reader for the type the program states. Here
// the tree is the one node and Bun build too: a dictionary for an object, an
// array of any values, and the scalars.
import { documents } from "../json-parse-typed/source.ts";

const DOCS = documents(8);

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function weight(value: unknown): number {
  if (typeof value === "string") return value.length;
  if (typeof value === "number") return value | 0;
  if (typeof value === "boolean") return value ? 1 : 2;
  let total = 3;
  if (Array.isArray(value)) {
    for (let index = 0; index < value.length; index++) total = (total + weight(value[index])) | 0;
  } else if (isRecord(value)) {
    for (const key of Object.keys(value)) total = (total + key.length + weight(value[key])) | 0;
  }
  return total;
}

export function work(offset: number): number {
  let sum = 0;
  const mask = DOCS.length - 1;
  const start = (offset | 0) & mask;
  for (let i = 0; i < DOCS.length; i++) {
    sum = (sum + weight(JSON.parse(DOCS[(start + i) & mask]))) | 0;
  }
  return sum;
}

export const seed = 0;
