// `fs.cp` and `fs.watch` read an `ignore` option whose union holds an array
// beside a string, a RegExp and a callback, and only its string arm is used.
// The control's field holds a string alone.
type IgnorePattern = string | RegExp | ((path: string) => boolean) | string[] | null;
interface Options { ignore?: IgnorePattern; }
interface StringOptions { ignore?: string; }
function readIgnore(options: Options): number {
  const ignore = options.ignore;
  return typeof ignore === "string" ? ignore.length : 0;
}
function readStringIgnore(options: StringOptions): number {
  const ignore = options.ignore;
  return typeof ignore === "string" ? ignore.length : 0;
}
export function subject(value: number): number {
  return value + readIgnore({ignore: "tmp"});
}
export function control(value: number): number {
  return value + readStringIgnore({ignore: "tmp"});
}
