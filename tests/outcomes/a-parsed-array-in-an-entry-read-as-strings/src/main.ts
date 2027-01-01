// An entry of a `Record<string, unknown>` a parse read is the untyped tree of
// its value, whose arrays hold tagged values. Read as a `string[]`, a tag was
// followed as a string: SIGSEGV on C and LLVM, a ClassCastException on the JVM.
// The cast stops the program by name.
//
// The control gives the entries their type.
const TEXT = '{"tags":["ab","cd"]}';
const typed: Record<string, string[]> = JSON.parse(TEXT);
observe("ab!cd", typed.tags[0] + "!" + typed.tags[1]);
const message: Record<string, unknown> = JSON.parse(TEXT);
const tags = message.tags as string[];
observe("ab!cd", tags[0] + "!" + tags[1]);
done();
