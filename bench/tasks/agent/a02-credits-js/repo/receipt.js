const { earnedCredit } = require('./credits');

function receipt(prices) {
  return { entries: prices.length, credit: earnedCredit(prices) };
}

module.exports = { receipt };
