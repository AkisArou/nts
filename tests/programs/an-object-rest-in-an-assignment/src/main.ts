let trace = "";
const source = {
    get excluded() { trace += "x"; return 1; },
    get value() { trace += "v"; return 2; },
};
let excluded = 0;
const destination = { rest: { value: 0 } };

function target() {
    trace += "t";
    return destination;
}

({ excluded, ...target().rest } = source);
console.log(excluded, destination.rest.value, trace);

trace = "";
excluded = source.excluded;
target().rest = { value: source.value };
console.log(excluded, destination.rest.value, trace);
