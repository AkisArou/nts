const floatParser = parseFloat;
let integerParser = Number.parseInt;

export function readParseFloat(): unknown {
  return floatParser;
}

export function readParseInt(): unknown {
  return integerParser;
}
