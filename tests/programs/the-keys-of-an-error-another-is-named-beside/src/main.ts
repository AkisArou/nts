// A `name` given to one error makes no key of another class's. What `new Error`
// made is no `Failure`, and `Holder` is no error at all.
//
// The control names the errors it lists in their constructor.

class Failure extends Error {
  code = "E_FAILED";
}

class Named extends Error {
  code = "E_NAMED";

  constructor(message: string) {
    super(message);
    this.name = "Named";
  }
}

class Holder {
  name = "";
  size = 0;
}

export function control(n: number): string {
  return Object.keys(new Named(`m${n}`)).join();
}

export function besideAnother(n: number): string {
  const abort = new Error("stopped");
  abort.name = `Abort${n}`;
  const failure = new Failure(`m${n}`);
  return `${abort.name} ${abort.message} ${Object.keys(failure).join()} ${JSON.stringify(failure)}`;
}

export function besideAHolder(n: number): string {
  const holder = new Holder();
  holder.name = `h${n}`;
  holder.size += n;
  return `${JSON.stringify(holder)} ${Object.keys(new Failure(holder.name)).join()}`;
}

for (const n of [0, 3]) {
  console.log(control(n));
  console.log(besideAnother(n));
  console.log(besideAHolder(n));
}
