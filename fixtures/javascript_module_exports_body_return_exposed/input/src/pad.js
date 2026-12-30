module.exports = function pad(str, width, ch = ' ') {
  return str + ch.repeat(Math.max(0, width - str.length));
};
