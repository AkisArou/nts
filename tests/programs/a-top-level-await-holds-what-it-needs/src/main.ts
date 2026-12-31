// What a module holds across its own `await`: strings built before the wait and
// used after it, arrays, a map being iterated and a loop variable a closure
// keeps. Each is released once, on the path where the promise rejects as well,
// which the counted build checks.
//
// The control is `a-module-chain-that-never-waits`.

const later = (text: string) =>
  new Promise<string>((resolve) => { setTimeout(() => resolve(text + "!"), 0); });
const refused = (text: string) =>
  new Promise<string>((_, reject) => { setTimeout(() => reject(new Error(text + "?")), 0); });

let all = "";
const list: string[] = [];
for (const word of ["a", "b", "c"]) {
  const before = all + word;
  all = before + (await later(word)) + before;
  list.push(all);
}
console.log("all", all, list.join());

for (const word of ["x", "y"]) {
  const held = [word + "1", word + "2"];
  try { console.log("no", held[0] + (await refused(word + held.length))); }
  catch (error) { console.log("held", held.join("/"), (error as Error).message); }
}

const map = new Map<string, string>();
map.set("k" + all.length, await later("v"));
for (const [key, value] of map) { await 0; console.log("entry", key, value); }

const readers: (() => string)[] = [];
for (let i = 0; i < 3; i++) { const text = await later("f" + i); readers.push(() => text + i); }
console.log("readers", readers.map((read) => read()).join());

export {};
