function parseReading(text) {
  if (text.trim() === '') return null;
  const value = Number(text);
  return Number.isFinite(value) ? value : null;
}

module.exports = { parseReading };
