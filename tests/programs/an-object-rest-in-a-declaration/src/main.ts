let trace = "";
function makeSource() {
    return {
        get omit() { trace += "x"; return 1; },
        get last() { trace += "l"; return 2; },
        get 3() { trace += "3"; return 3; },
        get first() { trace += "f"; return 4; },
    };
}

const source = makeSource();
const { omit, ...rest } = source;
console.log(omit, Object.keys(rest).join(","), rest[3], rest.last, rest.first, trace);

trace = "";
const controlSource = makeSource();
const controlOmit = controlSource.omit;
const control = { 3: controlSource[3], last: controlSource.last, first: controlSource.first };
console.log(controlOmit, Object.keys(control).join(","), control[3], control.last, control.first, trace);
