export default class Token { static x: number = 7; }
type Supplier = typeof Token;
namespace Subject {
    declare const Token: Supplier;
    export function read(): number { return Token.x; }
}
export function arm() { return Subject.read(); }
export function control() { return Token.x; }
