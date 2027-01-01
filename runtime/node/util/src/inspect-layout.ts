// Shared line layout for inspected values, from Node's util.inspect.

import { measureStringWidth } from "./width-columns.ts";

export interface InspectLayout {
  indentationLvl: number;
  breakLength: number;
  currentDepth: number;
  compact: number | boolean;
  colors: boolean;
}

/**
 * One line when it fits, one entry per line when it does not.
 *
 * Upstream `reduceToSingleString`. The six-entry cap is not about width: an
 * object with many keys reads better stacked even when it would fit, and node
 * applies it to objects but not to arrays.
 */
export function reduceToSingleString(
  ctx: InspectLayout,
  output: string[],
  base: string,
  open: string,
  close: string,
  isArrayLike: boolean,
  recurseTimes: number,
  padStart: boolean,
  hasMore: boolean,
): string {
  if (ctx.compact !== false) {
    const limit = typeof ctx.compact === "number" ? ctx.compact : 3;
    let entries = output;
    if (isArrayLike && output.length > 6) {
      entries = groupArrayElements(ctx, output, padStart, hasMore);
    }
    // `compact: 3` means "combine a subtree less than three levels deep". A
    // deeper one reads better stacked even when it would fit on a line, and
    // grouping having changed the entries rules out combining them again.
    if (limit >= 1 && ctx.currentDepth - recurseTimes < limit && entries.length === output.length) {
      const start = output.length + ctx.indentationLvl + open.length + base.length + 10;
      if (!open.includes("\n") && isBelowBreakLength(ctx, output, start, base)) {
        const joined = output.join(", ");
        if (!joined.includes("\n")) {
          return `${base ? `${base} ` : ""}${open} ${joined} ${close}`;
        }
      }
    }
    output = entries;
  }
  const indentation = `\n${" ".repeat(ctx.indentationLvl)}`;
  return `${base ? `${base} ` : ""}${open}${indentation}  ${output.join(
    `,${indentation}  `,
  )}${indentation}${close}`;
}

/**
 * Lay short array entries out as a padded grid, node's `groupArrayElements`.
 *
 * Thirty numbers one per line is unreadable and thirty numbers on one line is
 * too wide, so node picks a column count from the entry widths and pads to it.
 * Numbers are right-aligned and everything else left-aligned, which is why the
 * original values are needed here and not just their rendered form.
 *
 * The column arithmetic is upstream's, constants included. It is a fitted
 * heuristic rather than a derivation, and changing it changes the output.
 */
function groupArrayElements(
  ctx: InspectLayout,
  output: string[],
  padStart: boolean,
  hasMore: boolean,
): string[] {
  let totalLength = 0;
  let maxLength = 0;
  let i = 0;
  // A trailing "... n more items" is not part of the grid.

  const outputLength = hasMore ? output.length - 1 : output.length;
  const separatorSpace = 2; // ", "
  const dataLen = new Array<number>(outputLength);

  for (; i < outputLength; i++) {
    const entry = output[i] ?? "";
    const len = measureStringWidth(ctx.colors ? stripInspectColors(entry) : entry);
    dataLen[i] = len;
    totalLength += len + separatorSpace;
    if (maxLength < len) maxLength = len;
  }

  const actualMax = maxLength + separatorSpace;
  if (
    actualMax * 3 + ctx.indentationLvl < ctx.breakLength &&
    (totalLength / actualMax > 5 || maxLength <= 6)
  ) {
    const approxCharHeights = 2.5;
    const averageBias = Math.sqrt(actualMax - totalLength / output.length);
    const biasedMax = Math.max(actualMax - 3 - averageBias, 1);
    const columns = Math.min(
      Math.round(Math.sqrt(approxCharHeights * biasedMax * outputLength) / biasedMax),
      Math.floor((ctx.breakLength - ctx.indentationLvl) / actualMax),
      (typeof ctx.compact === "number" ? ctx.compact : 3) * 4,
      15,
    );
    if (columns <= 1) {
      return output;
    }

    const maxLineLength: number[] = [];
    for (let c = 0; c < columns; c++) {
      let lineLength = 0;
      for (let j = c; j < outputLength; j += columns) {
        const length = dataLen[j] ?? 0;
        if (length > lineLength) lineLength = length;
      }
      maxLineLength.push(lineLength + separatorSpace);
    }

    const grouped: string[] = [];
    for (let start = 0; start < outputLength; start += columns) {
      const max = Math.min(start + columns, outputLength);
      let line = "";
      let j = start;
      for (; j < max - 1; j++) {
        const entry = output[j] ?? "";
        const padding = (maxLineLength[j - start] ?? 0) + entry.length - (dataLen[j] ?? 0);
        const cell = `${entry}, `;
        line += padStart ? cell.padStart(padding, " ") : cell.padEnd(padding, " ");
      }
      const entry = output[j] ?? "";
      if (padStart) {
        const padding =
          (maxLineLength[j - start] ?? 0) + entry.length - (dataLen[j] ?? 0) - separatorSpace;
        line += entry.padStart(padding, " ");
      } else {
        line += entry;
      }
      grouped.push(line);
    }
    if (hasMore) {
      grouped.push(output[outputLength] ?? "");
    }
    return grouped;
  }
  return output;
}

function isBelowBreakLength(ctx: InspectLayout, output: string[], start: number, base: string): boolean {
  let total = output.length + start;
  if (total + output.length > ctx.breakLength) {
    return false;
  }
  for (const entry of output) {
    if (entry.includes("\n")) {
      return false;
    }
    total += ctx.colors ? stripInspectColors(entry).length : entry.length;
    if (total > ctx.breakLength) {
      return false;
    }
  }
  return base === "" || !base.includes("\n");
}

/** Remove this module's `ESC [ digits m` styling before measuring. */
function stripInspectColors(value: string): string {
  let plain = "";
  let index = 0;
  while (index < value.length) {
    if (value.charCodeAt(index) === 27 && value[index + 1] === "[") {
      let end = index + 2;
      while (end < value.length) {
        const code = value.charCodeAt(end);
        if (code === 109) {
          index = end + 1;
          break;
        }
        if ((code < 48 || code > 57) && code !== 59) {
          break;
        }
        end += 1;
      }
      if (index > end) continue;
    }
    plain += value.charAt(index);
    index += 1;
  }
  return plain;
}

