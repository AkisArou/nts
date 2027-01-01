const rows = [
    { omit: 1, keep: 2 },
    { omit: 3, keep: 4 },
];

let previous = { keep: 0 };
for (const { omit, ...rest } of rows) {
    console.log(omit, rest.keep, rest === previous);
    previous = rest;
}

let omit = 0;
let remainder = { keep: 0 };
for ({ omit, ...remainder } of rows) {
    console.log(omit, remainder.keep);
}

previous = { keep: 0 };
for (const row of rows) {
    const omit = row.omit;
    const rest = { keep: row.keep };
    console.log(omit, rest.keep, rest === previous);
    previous = rest;
}

for (const row of rows) {
    omit = row.omit;
    remainder = { keep: row.keep };
    console.log(omit, remainder.keep);
}
