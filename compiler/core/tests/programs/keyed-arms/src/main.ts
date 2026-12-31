// Three records read and written by a key: one of several field types and ten
// names, one of one field type and ten names, one of several types and four.

interface Long {
  a: number; b: string; c: boolean; d: number; e: string;
  f: number; g: string; h: boolean; i: number; j: string;
}
interface Even {
  a: number; b: number; c: number; d: number; e: number;
  f: number; g: number; h: number; i: number; j: number;
}
interface Short { a: number; b: string; c: boolean; d: number }

export function longFirst(o: Long, k: keyof Long): string {
  return `first ${o[k]}`;
}
export function longSecond(o: Long, k: keyof Long): string {
  return `second ${o[k]}`;
}
export function evenFirst(o: Even, k: keyof Even): number {
  return o[k] + 1;
}
export function evenSecond(o: Even, k: keyof Even): number {
  return o[k] + 2;
}
export function shortFirst(o: Short, k: keyof Short): string {
  return `first ${o[k]}`;
}
export function shortSecond(o: Short, k: keyof Short): string {
  return `second ${o[k]}`;
}
