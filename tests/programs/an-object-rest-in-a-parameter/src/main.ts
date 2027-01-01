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
    const rest = "additional" in source
        ? { kept: source.kept, additional: source.additional }
        : { kept: source.kept };
    console.log(omitted, Object.keys(rest).join(","), rest.kept, rest.additional);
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
