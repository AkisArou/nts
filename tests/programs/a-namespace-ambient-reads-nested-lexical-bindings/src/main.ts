const NaN = "module NaN";
const Number = 17;
const String = true;

namespace Outer {
    function Number(): string { return "outer Number"; }

    export namespace Ambient {
        declare const NaN: string;
        declare const Number: () => string;

        export function readOuterAmbient(): string {
            return NaN + "/" + Number();
        }
    }

    export namespace Lexical {
        export function readOuterLexical(): string {
            return NaN + "/" + Number();
        }
    }

    export namespace Middle {
        function String(): string { return "middle String"; }

        export namespace Ambient {
            declare const NaN: string;
            declare const Number: () => string;
            declare const String: () => string;

            export function readMiddleAmbient(n: number): string {
                const bindings = NaN + "/" + Number() + "/" + String();
                return n < 0 ? "-" + bindings : bindings;
            }
        }

        export namespace Lexical {
            export function readMiddleLexical(n: number): string {
                const bindings = NaN + "/" + Number() + "/" + String();
                return n < 0 ? "-" + bindings : bindings;
            }
        }
    }
}

export function outerAmbient(): string { return Outer.Ambient.readOuterAmbient(); }
export function outerLexical(): string { return Outer.Lexical.readOuterLexical(); }
export function middleAmbient(n: number): string { return Outer.Middle.Ambient.readMiddleAmbient(n); }
export function middleLexical(n: number): string { return Outer.Middle.Lexical.readMiddleLexical(n); }
