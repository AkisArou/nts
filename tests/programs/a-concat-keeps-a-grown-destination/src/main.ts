// Under RC the copy of the suffix feeds nts_str_append with the existing
// prefix. readAgain keeps its prefix live and cannot consume it.

export function lastRead(a: string, b: string, c: string, n: number): string {
  let prefix = "";
  for (let i = 0; i <= (n & 3); i++) prefix += a;
  if (prefix.length === 0) return c;
  return prefix + (c + b + a);
}

export function readAgain(a: string, b: string, c: string, n: number): string {
  let prefix = "";
  for (let i = 0; i <= (n & 3); i++) prefix += a;
  if (prefix.length === 0) return c;
  const result = prefix + (c + b + a);
  return result + "/" + prefix;
}

export function branchLocalLastRead(a: string, n: number): string {
  let prefix = "";
  for (let i = 0; i <= (n & 3); i++) prefix += a;
  const value = (n & 1) !== 0 ? n : Infinity;
  return Number.isFinite(value) ? prefix + String(value) : prefix + "null";
}
