// expect: a read of ambient `errorOption` declared as `"cause"` whose runtime supplier has type `number`
// Control: replace the supplier with `const errorOption = "cause";`.
const errorOption: number = 4;

namespace Trial {
    declare const errorOption: "cause";

    export function readOption(): number {
        const error = new Error("x", { [errorOption]: 16 });
        return Number(error.cause ?? 0);
    }
}

export function read(): number { return Trial.readOption(); }
