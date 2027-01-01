// `new this()` in a static method makes an instance of the class the method was
// called through, and `this` as a value is that class.

class Model {
  static made = 0;
  id: number;
  constructor(id: number) {
    this.id = id;
  }
  static create(id: number): Model {
    this.made++;
    return new this(id);
  }
  static isSelf(other: unknown): boolean {
    return other === this;
  }
  // The receiver as an active record writes it: the caller's type is made.
  static typed<T extends Model>(this: new (id: number) => T, id: number): T {
    return new this(id);
  }
  label(): string {
    return "model" + this.id;
  }
}

class User extends Model {
  override label(): string {
    return "user" + this.id;
  }
}

class Admin extends User {
  level = 3;
  override label(): string {
    return "admin" + this.id + "/" + this.level;
  }
}

export function factories(n: number): string {
  return Model.create(n).label() + "," + User.create(n).label() + "," + Admin.create(n).label();
}

export function typedFactories(n: number): string {
  const admin = Admin.typed(n);
  return Model.typed(n).label() + "," + User.typed(n).label() + "," + admin.label() + "," + admin.level;
}

export function instances(n: number): string {
  const user = User.create(n);
  const model = Model.create(n);
  return String(user instanceof User) + String(model instanceof User) + String(Admin.create(n) instanceof User);
}

export function identity(): string {
  return [
    Model.isSelf(Model),
    User.isSelf(User),
    User.isSelf(Model),
    Model.isSelf(User),
  ].join();
}

// Each class counts what it made once its first write gives it a count.
export function counts(): string {
  Model.made = 0;
  User.made = 10;
  Model.create(1);
  User.create(2);
  User.create(3);
  return Model.made + "," + User.made;
}
