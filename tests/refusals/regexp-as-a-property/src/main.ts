// expect: nothing refused
// Both classes can store their constructor arguments in readonly fields.

export class Representable {
  readonly pattern: string;
  readonly allowsEmpty: boolean;

  constructor(pattern: string) {
    this.pattern = pattern;
    this.allowsEmpty = pattern.length === 0;
  }
}

export class Subject {
  readonly pattern: string;
  readonly expression: RegExp;

  constructor(pattern: string, expression: RegExp) {
    this.pattern = pattern;
    this.expression = expression;
  }
}
