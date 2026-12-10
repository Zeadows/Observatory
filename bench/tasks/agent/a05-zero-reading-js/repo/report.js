const { parseReading } = require('./parse');

function report(readings) {
  return readings.map(parseReading).filter(Boolean).join(', ');
}

module.exports = { report };
