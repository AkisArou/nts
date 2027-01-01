import { documents } from "../json-parse-typed/source.ts";

type Json = string | number | boolean | null | Json[] | { [key: string]: Json };

const DOCS = documents(8);

function weight(value: Json): number {
  if (typeof value === "number") return value | 0;
  if (typeof value === "string") return value.length;
  if (typeof value === "boolean") return value ? 1 : 2;
  if (value === null) return 3;

  let total = 3;
  if (Array.isArray(value)) {
    for (let i = 0; i < value.length; i++) total = (total + weight(value[i])) | 0;
  } else {
    for (const key of Object.keys(value)) total = (total + key.length + weight(value[key])) | 0;
  }
  return total;
}

export function work(offset: number): number {
  const value: Json = JSON.parse(DOCS[(offset | 0) & 7]);
  return (weight(value) + JSON.stringify(value).length) | 0;
}

export const seed = 0;
