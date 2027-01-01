export function dictionaries(n: number): number {
  const value = (n | 0) % 1000 + 0;
  const values = Object.create(null) as Record<string, number>;
  values.z = value;
  values["12"] = value + 1;
  values["2"] = value + 2;
  console.log(values);
  console.log({ values });
  console.log(Object.create(null) as Record<string, number>);
  return n;
}

export function dictionariesControl(n: number): number {
  const value = (n | 0) % 1000 + 0;
  const fields = " { '2': " + String(value + 2) + ", '12': " + String(value + 1) + ", z: " + String(value) + " }";
  console.log("[Object: null prototype]" + fields);
  console.log("{ values: [Object: null prototype]" + fields + " }");
  console.log("[Object: null prototype] {}");
  return n;
}
