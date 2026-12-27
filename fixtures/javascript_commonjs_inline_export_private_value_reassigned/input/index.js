var UNITS = /^(\d+)(kb|gb)$/;

exports.parse = function parse(s) {
  var m = UNITS.exec(s);
  if (!m) return null;
  return Number(m[1]) * (m[2] === 'kb' ? 1024 : 1048576);
};

exports.reset = function reset() { UNITS = /x/; };
