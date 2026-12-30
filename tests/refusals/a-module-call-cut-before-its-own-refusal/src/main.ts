// expect: The cut includes calls to `install`.
// control: remove the Object.setPrototypeOf calls, then exports.run(3) === 4

let registered: ((n: number) => number) | undefined;

function install(callback: (n: number) => number): void {
  if (registered !== undefined) registered = callback;
}

class Registration {
  static {
    registered = (n) => {
      Object.setPrototypeOf({n}, null);
      return n;
    };
    install((n) => {
      Object.setPrototypeOf({n}, null);
      return n + 1;
    });
  }
}

export function run(n: number): number { return registered?.(n) ?? 0; }
