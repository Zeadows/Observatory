const fs = require('node:fs');

function loadCache(file) {
  if (!fs.existsSync(file)) return {};
  return JSON.parse(fs.readFileSync(file, 'utf8'));
}

function saveCache(file, data) {
  fs.writeFileSync(file, JSON.stringify(data, null, 2));
}

module.exports = { loadCache, saveCache };
