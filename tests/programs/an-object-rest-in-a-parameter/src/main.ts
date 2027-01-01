interface Options {
    omitted: number;
    kept: string;
    additional?: number;
}

function read({ omitted, ...rest }: Options): void {
    console.log(omitted, Object.keys(rest).join(","), rest.kept, rest.additional);
}

function control(source: Options): void {
    const omitted = source.omitted;
    if ("additional" in source) {
        const rest = { kept: source.kept, additional: source.additional };
        console.log(omitted, Object.keys(rest).join(","), rest.kept, rest.additional);
    } else {
        const rest = { kept: source.kept };
        console.log(omitted, Object.keys(rest).join(","), rest.kept, undefined);
    }
}

const absent: Options = { omitted: 1, kept: "a" };
const present: Options = { omitted: 2, kept: "b", additional: 3 };
const undefinedValue: Options = { omitted: 3, kept: "c", additional: undefined };
read(absent);
read(present);
read(undefinedValue);
control(absent);
control(present);
control(undefinedValue);
