export function precision(useWidth: boolean): string {
  const width: [number?] = [];
  if (useWidth) width.push(2);
  return (1.2345).toPrecision(...width);
}

export function exponential(useWidth: boolean): string {
  const width: [number?] = [];
  if (useWidth) width.push(2);
  return (1.2345).toExponential(...width);
}

export function direct(useWidth: boolean): string {
  const width: [number?] = [];
  if (useWidth) width.push(2);
  return (1.2345).toPrecision(width[0]) + "/" + (1.2345).toExponential(width[0]);
}

export function twoOptionalSlots(useWidth: boolean): string {
  const width: [number?, number?] = [];
  if (useWidth) width.push(2, 0);
  // @ts-expect-error JavaScript ignores the second argument, which would be an invalid precision.
  return (1.2345).toPrecision(...width);
}

type FixedWidth = [digits: number, ignored: string];

export function fixedFields(useWidth: boolean): string {
  const width: FixedWidth = [useWidth ? 2 : 3, "ignored"];
  // @ts-expect-error JavaScript ignores the extra argument from the mixed tuple.
  const precision = (1.2345).toPrecision(...width);
  // @ts-expect-error JavaScript ignores the extra argument from the mixed tuple.
  return precision + "/" + (1.2345).toExponential(...width);
}
