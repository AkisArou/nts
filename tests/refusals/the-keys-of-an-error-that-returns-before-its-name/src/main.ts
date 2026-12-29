// expect: an `Object` static or `for...in` over an error whose `name` the program may assign, which can make it a key
//
// The constructor may return before it assigns `name`.
//
// The control assigns it first.

class Late extends Error {
  code: string;

  constructor(code: string) {
    super("m");
    this.code = code;
    if (code === "") return;
    this.name = "Late";
  }
}

class Early extends Error {
  code: string;

  constructor(code: string) {
    super("m");
    this.name = "Early";
    this.code = code;
    if (code === "") return;
    this.code += "!";
  }
}

export function listed(code: string): string {
  return Object.keys(new Late(code)).join();
}

export function control(code: string): string {
  return Object.keys(new Early(code)).join();
}
