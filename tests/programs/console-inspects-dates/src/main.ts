export function dates(n: number): number {
  const valid = new Date(n | 0);
  const invalid = new Date(NaN);
  console.log(valid, invalid);
  console.log({ date: valid });
  console.log(new Date(-8640000000000000));
  return n;
}

export function datesControl(n: number): number {
  const iso = new Date(n | 0).toISOString();
  console.log(iso, "Invalid Date");
  console.log("{ date: " + iso + " }");
  console.log(new Date(-8640000000000000).toISOString());
  return n;
}
