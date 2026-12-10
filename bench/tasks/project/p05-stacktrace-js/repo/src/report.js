function average(values) {
  let sum = 0;
  for (const v of values) sum += v;
  return sum / values.lenght;
}

function summary(values) {
  return { avg: average(values).toFixed(2) };
}

module.exports = { average, summary };
