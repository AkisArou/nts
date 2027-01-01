interface View<T> {
  value: T;
  readonly twice: T;
}

function make<T>(v: T) {
  return {
    value: v,
    get twice() { return v; },
    say() { return 1; },
  };
}

function numberFromView(view: View<number>): number { return view.twice; }
function stringFromView(view: View<string>): string { return view.twice; }

export function readCopies(n: number, s: string): string {
  const numberBox = make(n);
  const stringBox = make(s);
  return [
    String(numberBox.twice), String(numberFromView(numberBox)), String(numberBox["twice"]),
    stringBox.twice, stringFromView(stringBox), stringBox["twice"],
    Object.keys(numberBox).join(","), Object.keys(stringBox).join(","),
  ].join("|");
}
