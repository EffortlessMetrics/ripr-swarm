var res = Object.create(null);
res.set =
res.header = function header(field, val) {
  if (val !== undefined) { return field + ':' + val; }
  return field;
};
module.exports = res;
