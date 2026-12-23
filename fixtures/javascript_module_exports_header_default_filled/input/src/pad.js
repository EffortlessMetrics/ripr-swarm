module.exports = function pad(str, width, ch = '-') {
  return ch.repeat(Math.max(0, width - str.length)) + str;
};
