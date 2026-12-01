export const incoming = 23;
export function increment(n: number): number { return n + 4; }
export const lexicalNumber: number = 17;
namespace LibraryScope {
    declare const lexicalNumber: number;
    export function subjectExported(n: number): number { return lexicalNumber + n; }
}
export function readExportedLexical(n: number): number { return LibraryScope.subjectExported(n); }
