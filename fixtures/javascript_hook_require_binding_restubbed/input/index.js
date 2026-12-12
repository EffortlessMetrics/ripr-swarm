exports.check = function check(v) {
  if (typeof v === 'string') return 'bad';
  return null;
};
