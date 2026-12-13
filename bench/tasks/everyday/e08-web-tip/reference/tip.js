function calculateTip(bill, percent, people) {
  if (!Number.isFinite(bill) || bill < 0 || !Number.isFinite(percent) || percent < 0 ||
      !Number.isInteger(people) || people < 1) return null;
  return Math.round((bill * (1 + percent / 100) / people + Number.EPSILON) * 100) / 100;
}

if (typeof module !== "undefined") module.exports = { calculateTip };

if (typeof document !== "undefined") {
  document.getElementById("tip-form").addEventListener("submit", (event) => {
    event.preventDefault();
    const values = ["bill", "tip-percent", "people"].map(id => document.getElementById(id).valueAsNumber);
    const amount = calculateTip(...values);
    document.getElementById("per-person").textContent =
      amount === null ? "Check the amounts and number of people." : `$${amount.toFixed(2)} per person`;
  });
}
