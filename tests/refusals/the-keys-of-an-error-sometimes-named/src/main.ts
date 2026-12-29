// expect: an `Object` static or `for...in` over an error whose `name` the program may assign, which can make it a key
//
// The constructor assigns `name` for some arguments only, so some errors of the
// class have it for a key and others do not.
//
// The control always assigns it.

class Sometimes extends Error {
  code: string;

  constructor(code: string) {
    super("m");
    this.code = code;
    if (code !== "") this.name = "Sometimes";
  }
}

class Always extends Error {
  code: string;

  constructor(code: string) {
    super("m");
    this.code = code;
    this.name = code === "" ? "None" : "Always";
  }
}

export function listed(code: string): string {
  return Object.keys(new Sometimes(code)).join();
}

export function control(code: string): string {
  return Object.keys(new Always(code)).join();
}
