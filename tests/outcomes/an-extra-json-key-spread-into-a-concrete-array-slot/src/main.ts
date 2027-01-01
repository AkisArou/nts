// run: build
// #1860. The final spread stops by name when a parsed extra would replace a
// concrete collection slot. The preceding controls agree with node.

interface Row { alpha: number }

function concrete(text: string): string {
  const row: Row = JSON.parse(text);
  const result = { extra: [0], ...row };
  return Object.keys(result).join(",") + ":" + JSON.stringify(result);
}

function erased(text: string): string {
  const row: Row = JSON.parse(text);
  const result = { extra: [0] as unknown, ...row };
  return Object.keys(result).join(",") + ":" + JSON.stringify(result);
}

const withExtra = '{"alpha":1,"extra":[2]}';
console.error("absent: " + concrete('{"alpha":1}'));
console.error("erased: " + erased(withExtra));
console.error("concrete: " + concrete(withExtra));
