function earnedCredit(prices) {
  return prices.reduce((credit, price) => credit + Math.floor(price / 2), 0);
}

module.exports = { earnedCredit };
