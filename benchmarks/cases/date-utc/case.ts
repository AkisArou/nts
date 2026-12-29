export const seed = 2024;

export function dateUtc(year: number): number {
  const date = new Date(Date.UTC(year, 1, 29, 17, 26, 5, 371));
  return date.getTime() + date.getUTCMonth() + date.getUTCDate() + date.getUTCHours();
}
