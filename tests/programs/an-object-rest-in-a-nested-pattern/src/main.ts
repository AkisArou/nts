const key = Symbol("kept");
const source = { outer: { omitted: 1, kept: 2, [key]: 3 } };

const { outer: { omitted, ...rest } } = source;
console.log(omitted, rest.kept, rest[key]);

const object = source.outer;
const controlOmitted = object.omitted;
const control = { kept: object.kept, [key]: object[key] };
console.log(controlOmitted, control.kept, control[key]);
