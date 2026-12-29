// `JSON.stringify(value, null, 2)` of a typed configuration: the text a tool
// writes to a file a person reads.

interface Rule {
  name: string;
  level: number;
  enabled: boolean;
  files: string[];
}

interface Config {
  version: number;
  rules: Rule[];
  limits: { depth: number; width: number };
  extra: string[];
}

function config(at: number): Config {
  const rules: Rule[] = [];
  for (let i = 0; i < 12; i++) {
    rules.push({ name: `rule-${i}`, level: (i + at) % 3, enabled: i % 2 === 0, files: ["src/**/*.ts", "test/{a,b}.ts"] });
  }
  return { version: at, rules, limits: { depth: 8, width: 100 }, extra: [] };
}

const CONFIGS: Config[] = [];
for (let at = 0; at < 8; at++) CONFIGS.push(config(at));

export function work(seed: number): number {
  let total = 0;
  for (let round = 0; round < 64; round++) {
    total = (total + JSON.stringify(CONFIGS[(round + seed) & 7], null, 2).length) | 0;
  }
  return total;
}

export const seed = 3;
