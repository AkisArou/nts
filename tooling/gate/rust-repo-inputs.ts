import { posix } from "node:path";
import type { ModuleDeclarations } from "./reader-inputs/main.ts";
import { rustTokens, type RustToken } from "./rust-test-paths.ts";

export const REPO_INPUT_OWNER = "compiler/test-support/repo_input.rs";
const SCRATCH_OWNER = "compiler/test-support/scratch.rs";
const forms = ["file", "project", "directory"] as const;
type Form = typeof forms[number];
export type RepoInputClaim = { file: string; line: number; form: Form; path: string };
export type RawInputKind = "manifest-directory" | "repository-path";
export type RawInputSite = { file: string; line: number; kind: RawInputKind; expression: string };
type PackageInputs = { packages: ReadonlySet<string>; tracked: ReadonlySet<string>; testMount?: boolean };

const conventionalTest = /(?:^|\/)(?:tests|test-support)\/|_tests?(?:\/|\.rs$)|\/tests?\.rs$/;
const repositoryPrefix = /^(?:\.\/)*(?:\.\.\/|(?:benchmarks|build|compiler|docs|examples|results|runtime|tests|third_party|tooling)\/)/;
const pathArguments = new Set([
  "arg", "args", "canonicalize", "current_dir", "exists", "is_dir", "is_file",
  "join", "metadata", "open", "push", "read", "read_dir", "read_link", "read_to_string",
  "symlink_metadata", "try_exists",
]);
const pathType = new Set(["Path", "PathBuf", "Utf8Path", "Utf8PathBuf"]);
const qualifiedPathFunctions = new Set(["std::fs::copy", "fs::copy", "std::path::absolute", "path::absolute"]);
const expressionPrefixes = new Set(["=", ";", ",", ":", "&", "|", "break", "if", "in", "match", "return", "while", "yield"]);
const compileIncludes = new Set(["include", "include_bytes", "include_str"]);
const normalize = (tokens: readonly RustToken[]): string => tokens.map(token =>
  token.children ? token.text + normalize(token.children) + ({ "(": ")", "[": "]", "{": "}" }[token.text] ?? "") : token.text
).join(" ");

function stringLiteral(token: RustToken | undefined): string | undefined {
  if (!token?.literal) return undefined;
  const raw = /^r(#{0,255})"([\s\S]*)"\1$/.exec(token.text);
  if (raw) return raw[2];
  if (!token.text.startsWith('"')) return undefined;
  // Decode Rust's string escapes before identifying path syntax.
  const converted = token.text.replace(/\\(?:\\|x([\da-fA-F]{2})|u\{([\da-fA-F_]+)\}|\r?\n\s*)/g, (escape: string, byte?: string, scalar?: string) => {
    if (escape === "\\\\") return escape;
    if (byte !== undefined) return "\\u00" + byte;
    if (scalar !== undefined) {
      const codePoint = Number.parseInt(scalar.replaceAll("_", ""), 16);
      return codePoint <= 0x10ffff ? JSON.stringify(String.fromCodePoint(codePoint)).slice(1, -1) : escape;
    }
    return "";
  });
  try { return JSON.parse(converted) as string; } catch { return undefined; }
}

function portablePath(value: string | undefined): value is string {
  return value !== undefined && !/[\\:\x00-\x1f]/.test(value)
    && value.split("/").every(part => part.length > 0 && part !== "." && part !== "..");
}

function isTestAttribute(tokens: readonly RustToken[]): boolean {
  const mentionsTest = (items: readonly RustToken[]): boolean => items.some((item, index) =>
    !item.literal && (item.text === "test" || items[index - 1]?.text !== "not" && item.children !== undefined && mentionsTest(item.children)));
  if (tokens[0]?.text === "test") return true;
  if (tokens[0]?.text !== "cfg") return false;
  const condition = tokens[1]?.children;
  return !!condition && condition[0]?.text !== "not" && mentionsTest(condition);
}

function pathCallee(tokens: readonly RustToken[], index: number): string | undefined {
  const name = tokens[index - 1]?.text;
  const qualifier = tokens[index - 2]?.text;
  const owner = tokens[index - 3]?.text ?? "";
  const constructor = qualifier === "::" && (
    pathType.has(owner) && (name === "new" || name === "from") || owner === "Command" && name === "new"
  );
  if (!name) return undefined;
  if (qualifier === ".") {
    if (name === "join" && sequenceReceiver(tokens, index - 2)) return undefined;
    return pathArguments.has(name) ? "." + name : undefined;
  }
  const needsQualifiedName = name === "copy" && owner === "fs" || name === "absolute" && owner === "path";
  if (qualifier !== "::" || !(constructor || pathArguments.has(name) || needsQualifiedName)) return undefined;
  let start = index - 1;
  while (tokens[start - 1]?.text === "::" && /^[A-Za-z_]\w*$/.test(tokens[start - 2]?.text ?? "")) start -= 2;
  const callee = tokens.slice(start, index).map(token => token.text).join("");
  return !needsQualifiedName || qualifiedPathFunctions.has(callee) ? callee : undefined;
}

function firstArgument(tokens: readonly RustToken[]): readonly RustToken[] {
  const comma = tokens.findIndex(token => token.text === ",");
  return comma === -1 ? tokens : tokens.slice(0, comma);
}

/** Borrowing and grouping preserve an operand's role. An arbitrary nested
 * call's inputs have their own roles, even when its result supplies a path. */
function operand(tokens: readonly RustToken[]): readonly RustToken[] {
  while (tokens.length) {
    if (tokens[0]?.text === "&") tokens = tokens.slice(1);
    else if (tokens.length === 1 && tokens[0]?.text === "(" && tokens[0].children) tokens = tokens[0].children;
    else break;
  }
  return tokens;
}

/** An inline array or vector joins text. Brackets following an expression
 * index that expression, and the indexed value can still be a path. */
function sequenceReceiver(tokens: readonly RustToken[], end: number): boolean {
  const value = tokens[end - 1];
  if (!value?.children) return false;
  const prefix = tokens[end - 2];
  if (prefix?.text === "!" && tokens[end - 3]?.text === "vec") return true;
  const arrowHead = tokens[end - 3];
  const afterMatchArrow = prefix?.text === ">" && arrowHead?.text === "=" && arrowHead.end === prefix.start;
  if (prefix && !afterMatchArrow && !expressionPrefixes.has(prefix.text)) return false;
  if (value.text === "[") return true;
  if (value.text !== "(") return false;
  const grouped = operand(value.children);
  return sequenceReceiver(grouped, grouped.length);
}

/** Git tracks files. A Rust enumeration can name any directory that holds one. */
export function repoInputPaths(files: Iterable<string>): ReadonlySet<string> {
  const paths = new Set<string>();
  for (const file of files) {
    paths.add(file);
    for (let directory = posix.dirname(file); !paths.has(directory); directory = posix.dirname(directory)) {
      paths.add(directory);
    }
  }
  return paths;
}

type PathOperand = { literal: RustToken; expression: string };

function pathOperands(callee: string, args: readonly RustToken[], inputs?: PackageInputs): PathOperand[] {
  const values = operand(firstArgument(args));
  const literalPath = (tokens: readonly RustToken[]): PathOperand | undefined => {
    const value = operand(tokens);
    const template = value.length === 3 && value[0]?.text === "format"
      && value[1]?.text === "!" && value[2]?.text === "(";
    const literal = template ? value[2]?.children?.[0] : value.length === 1 ? value[0] : undefined;
    const path = stringLiteral(literal);
    if (!literal || !path || path.includes("\0")) return undefined;
    const spelling = template ? normalize(value) : JSON.stringify(path);
    const expression = callee + "(" + spelling + ")";
    if (repositoryPrefix.test(path) && (template ? /^[\w.\-/{}:]+$/ : /^[\w.\-/]+$/).test(path)) {
      return { literal, expression };
    }
    if (!inputs || posix.isAbsolute(path)) return undefined;
    const brace = template ? path.indexOf("{") : -1;
    const anchor = brace < 0 ? path : path.slice(0, path.lastIndexOf("/", brace) + 1);
    if (!anchor) return undefined;
    const tracked = [...new Set([...inputs.packages].map(pkg=>posix.normalize(posix.join(pkg, anchor)).replace(/\/$/, "")))]
      .filter(candidate=>inputs.tracked.has(candidate)).sort();
    return tracked.length ? { literal, expression: expression + " -> " + tracked.join(", ") } : undefined;
  };
  if (callee === ".args" || callee.endsWith("::args")) {
    const elements = values.length === 1 && values[0]?.text === "[" ? values[0].children ?? [] : [];
    const paths: PathOperand[] = [];
    let start = 0;
    for (let index = 0; index <= elements.length; index++) {
      if (index < elements.length && elements[index]?.text !== ",") continue;
      const path = literalPath(elements.slice(start, index));
      if (path) paths.push(path);
      start = index + 1;
    }
    return paths;
  }
  const path = literalPath(values);
  return path ? [path] : [];
}

/** Inspect explicit calls and raw names. Runtime dataflow belongs to the wide trace. */
export function inspectRustRepoInputs(file: string, source: string, inputs?: PackageInputs) {
  const claims: RepoInputClaim[] = [], raw: RawInputSite[] = [], problems: string[] = [];
  if (file === REPO_INPUT_OWNER || file === SCRATCH_OWNER
      || !/(?:repo_input|")/.test(source)) return { claims, raw, problems };
  const line = (token: RustToken) => source.slice(0, token.start).split("\n").length;
  const report = (token: RustToken, message: string) => problems.push(`${file}:${line(token)}: ${message}`);
  function walk(tokens: readonly RustToken[], inTest: boolean, expression = ""): void {
    let pendingTest = false, statement = 0;
    for (let index = 0; index < tokens.length; index++) {
      const token = tokens[index]!;
      const previous = tokens[index - 1]?.text, next = tokens[index + 1];
      if (token.text === "[" && token.children && (previous === "#" || previous === "!" && tokens[index - 2]?.text === "#")) {
        if (previous === "!") inTest ||= isTestAttribute(token.children);
        else pendingTest ||= isTestAttribute(token.children);
        continue;
      }

      if (token.text === "repo_input" && !token.literal) {
        if (previous === "mod" && next?.text === ";") continue;
        if (previous === "::" && tokens[index - 2]?.text === "crate"
          && tokens[index - 3]?.text === "use" && next?.text === ";") continue;
        const form = tokens[index + 2]?.text as Form, call = tokens[index + 3];
        if (next?.text !== "::" || !forms.includes(form) || call?.text !== "(" || !call.children) {
          report(token, "use repo_input::file, repo_input::project or repo_input::directory directly");
          continue;
        }
        const [argument, comma, ...extra] = call.children;
        const path = stringLiteral(argument);
        if (!portablePath(path) || comma && comma.text !== "," || extra.length)
          report(token, `repo_input::${form} needs one literal repository-relative path`);
        else claims.push({ file, line: line(argument!), form, path });
        index += 3;
        continue;
      }

      if (token.children) {
        const macro = previous === "!" ? tokens[index - 2]?.text : undefined;
        if (macro && compileIncludes.has(macro)) continue;
        const envLookup = tokens[index - 3]?.text === "env" && previous !== "!"
          && ["var", "var_os"].includes(previous ?? "");
        if (inTest && (macro === "env" || macro === "option_env" || envLookup)
          && stringLiteral(token.children[0]) === "CARGO_MANIFEST_DIR") {
          const end = tokens.findIndex((entry, at) => at > index && entry.text === ";");
          raw.push({ file, line: line(token), kind: "manifest-directory",
            expression: expression || normalize(tokens.slice(statement, end === -1 ? tokens.length : end)) });
        }
        const callee = token.text === "(" ? pathCallee(tokens, index) : undefined;
        if (inTest && callee) {
          for (const path of pathOperands(callee, token.children, inputs)) {
            // Debt belongs to the operation, so a construction allowance
            // cannot be reused by an open, enumeration or command.
            raw.push({ file, line: line(path.literal), kind: "repository-path", expression: path.expression });
          }
        }
        walk(token.children, inTest || pendingTest, callee ? callee + normalize([token]) : "");
      }
      if (token.text === ";" || token.text === "{") {
        pendingTest = false;
        statement = index + 1;
      }
    }
  }
  walk(rustTokens(source), inputs?.testMount === true || conventionalTest.test(file));
  return { claims, raw, problems };
}

export function repoInputProblems(claims: readonly RepoInputClaim[], declarations: ReadonlyMap<string, ModuleDeclarations>): string[] {
  const problems: string[] = [];
  for (const { file, line, form, path } of claims) {
    const row = declarations.get(file);
    const input = form === "project" ? path + "/tsconfig.json" : path;
    const resolve = (specifier: string) => posix.normalize(posix.join(posix.dirname(file), specifier)).replace(/\/$/, "");
    const matching = row?.assets.filter(asset => resolve(asset.path) === input) ?? [];
    const covered = form === "project" ? matching.some(asset => asset.kind === "project-config" && asset.role === "compiled-program")
      : form === "directory" ? row?.assets.some(asset => {
        if (asset.kind !== "data" && asset.kind !== "conservative") return false;
        const root = resolve(asset.path);
        return root === "." || input === root || input.startsWith(root + "/");
      })
        : matching.some(asset => ["file", "optional-file", "module", "optional-module"].includes(asset.kind))
          || row?.imports.some(specifier => resolve(specifier) === input);
    if (!covered) problems.push(`${file}:${line}: undeclared Rust ${form} input ${input}; add it to tooling/gate/rust-runtime-inputs.json`);
  }
  return problems;
}
