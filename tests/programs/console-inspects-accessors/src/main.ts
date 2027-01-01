export function getters(n: number): number {
  const data = {
    value: n | 0,
    get item(): number { throw new Error("called getter"); },
    get paired(): number { throw new Error("called getter"); },
    set paired(_value: number) {},
  };
  console.log(data);
  return n;
}

export function gettersControl(n: number): number {
  console.log("{ value: " + String(n | 0) + ", item: [Getter], paired: [Getter/Setter] }");
  return n;
}
