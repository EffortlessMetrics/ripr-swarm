class Command {
  constructor() {
    this._verbose = false;
    this._showHint = false;
  }

  verbose(enabled) {
    this._verbose = enabled;
    return this;
  }
}

exports.Command = Command;
