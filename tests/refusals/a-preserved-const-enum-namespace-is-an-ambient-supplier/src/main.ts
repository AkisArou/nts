// expect: a read of ambient `Token`
const Token = { x: 7 };
namespace Outer {
    namespace Token {
        export const enum Choice { One = 3 }
    }
    export namespace Subject {
        declare const Token: { x: number };
        export function read(): number { return Token.x; }
    }
}
export function arm() { return Outer.Subject.read(); }
export function control() { return Token.x; }
