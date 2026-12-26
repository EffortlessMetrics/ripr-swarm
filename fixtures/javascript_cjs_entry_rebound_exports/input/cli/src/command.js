class Command {
  constructor(name) {
    this._name = name || '';
  }

  name(value) {
    if (value === undefined) return this._name;
    this._name = value.toUpperCase();
    return this;
  }
}

exports.Command = Command;
