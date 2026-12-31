// expect: which declares it -- has not been evaluated yet
// Two scripts share their constants, and nothing imports either: this one runs
// first, so `word` is not initialized when it is read. #1963 lets a module read
// what an `import()` evaluated without a static import of it; no `import()`
// reaches `word`.
// Control: read `word` inside a function that nothing calls while the scripts run.
const early = word.length;
console.log(early);
