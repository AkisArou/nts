// Print the TypeScript parser's verdicts and projected ASTs for Test262's
// lexically complete RegExp tokens. The Rust integration test checks them
// against the native frontend and the literal matcher parser.
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { Script } from "node:vm";
import { Parser } from "acorn";
import {
  ALTERNATIVE, CAPTURE, DOT, EMPTY, END, REFERENCE, REPEAT, SEQUENCE, SET, START,
  parsePattern, type PatternNode,
} from "../../../runtime/ecmascript/src/regexp/parser.ts";
import { IGNORE_CASE } from "../../../runtime/ecmascript/src/regexp/flags.ts";
import { contains, type Folding } from "../../../runtime/ecmascript/src/regexp/sets.ts";

class LiteralTokenizer extends Parser {
  validateRegExpFlags(): void {}
  validateRegExpPattern(): void {}
}

function inputRanges(node: PatternNode, folding: Folding): number[] {
  const end = 0x10000;
  const ranges = node.set.ranges;
  if ((node.flags & IGNORE_CASE) === 0) {
    return Array.from(ranges)
      .filter((_, index) => ranges[index & ~1]! < end)
      .map(bound => Math.min(bound, end));
  }
  // The interpreter stores canonical characters and folds each subject
  // character during matching. Compare the BMP inputs it actually accepts.
  const bounds: number[] = [];
  let inside = false;
  for (let point = 0; point < end; point++) {
    const accepted = contains(ranges, folding.canonical(point));
    if (accepted !== inside) bounds.push(point);
    inside = accepted;
  }
  if (inside) bounds.push(end);
  return bounds;
}

function shape(node: PatternNode, folding: Folding): unknown {
  const children = node.children.map(child => shape(child, folding));
  switch (node.kind) {
    case EMPTY: return ["empty"];
    case SEQUENCE: return children.length === 0 ? ["empty"] :
      children.length === 1 ? children[0] : ["sequence", ...children];
    case ALTERNATIVE: return ["alternatives", ...children];
    case SET: return ["set", ...inputRanges(node, folding)];
    case DOT: return ["set", 0, 10, 11, 13, 14, 8232, 8234, 65536];
    case START: return ["start"];
    case END: return ["end"];
    case CAPTURE: return ["capture", node.value, children[0]];
    case REFERENCE: return ["reference", node.references];
    case REPEAT: return ["repeat", node.minimum,
      Number.isFinite(node.maximum) ? node.maximum : null, node.greedy, children[0]];
    default: return ["other", node.kind, ...children];
  }
}

// Like the other Test262 readers, the oracle names the installed corpus
// itself; the Rust test that runs it names only this script.
const corpus = join(dirname(fileURLToPath(import.meta.url)),
  "../../../third_party/test262/test/language/literals/regexp");
const rows = new Map<string, { token: string; path: string; ast?: unknown; error?: string }>();

for (const file of readdirSync(corpus, { recursive: true, withFileTypes: true })) {
  if (!file.isFile() || !file.name.endsWith(".js")) continue;
  const path = join(file.parentPath, file.name);
  const source = readFileSync(path, "utf8");
  const tokenizer = LiteralTokenizer.tokenizer(source, { ecmaVersion: "latest" });
  try {
    for (const token of tokenizer) {
      if (token.type.label !== "regexp") continue;
      // Acorn supplies a value for RegExp tokens but omits it from Token's declaration.
      const { pattern, flags } = (token as typeof token & {
        value: { pattern: string; flags: string };
      }).value;
      const literal = source.slice(token.start, token.end);
      if (rows.has(literal)) continue;
      let nodeError: string | undefined;
      try {
        new Script("(" + literal + ")");
      } catch (error) {
        if (!(error instanceof SyntaxError)) throw error;
        nodeError = error.name;
      }
      try {
        const parsed = parsePattern(pattern, flags);
        if (nodeError !== undefined) throw new Error(`${path}: the TypeScript parser accepted ${literal}`);
        rows.set(literal, { token: literal, path, ast: shape(parsed.root, parsed.folding) });
      } catch (error) {
        if (!(error instanceof SyntaxError)) throw error;
        if (nodeError !== error.name) throw new Error(`${path}: the TypeScript parser rejected ${literal}`, { cause: error });
        rows.set(literal, { token: literal, path, error: error.name });
      }
    }
  } catch (error) {
    if (!(error instanceof SyntaxError) || !source.includes("phase: parse")) throw error;
    // The grammar comparison starts at a complete literal token. Lexical
    // negatives with an unfinished token belong to the frontend's lexer.
  }
}

process.stdout.write(JSON.stringify([...rows.values()]));
