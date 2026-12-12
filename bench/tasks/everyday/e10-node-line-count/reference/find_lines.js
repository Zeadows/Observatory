const fs = require("node:fs");

const [file, term, flag] = process.argv.slice(2);
if (file === undefined || term === undefined || (flag !== undefined && flag !== "--ignore-case")) {
  console.error("Usage: node find_lines.js FILE TEXT [--ignore-case]");
  process.exitCode = 1;
} else {
  try {
    const text = fs.readFileSync(file, "utf8");
    const lines = text ? text.replace(/\r?\n$/, "").split(/\r?\n/) : [];
    const query = flag ? term.toLowerCase() : term;
    console.log(lines.filter(line => (flag ? line.toLowerCase() : line).includes(query)).length);
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
