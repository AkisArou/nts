type Slot = number | string | undefined;

function fill(first: number, second: number): void {
  const values: Slot[] = [1];
  let routed: Slot[] = values;
  const put = (at: number, value: Slot): void => { routed[at] = value; };

  put(first, "value");
  const read = values[1];
  console.log(values.length, typeof read, 1 in values, Object.hasOwn(values, 1));
  let walked = "";
  values.forEach((value, index) => { walked += index + "=" + String(value) + ";"; });
  console.log(walked);

  put(second, undefined);
  const copy: Slot[] = values.slice();
  copy[2] = read;
  console.log(1 in values, 2 in values, 3 in values, 2 in copy, String(copy[2]));
  routed = [];
  console.log(routed.length);
}

fill(3, 1);
// Control: the two stores fill successive slots.
fill(1, 2);
