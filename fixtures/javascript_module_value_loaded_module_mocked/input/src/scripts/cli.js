const args = process.argv.slice(2);

const watch =
  !args.includes("--no-watch") &&
  !args.includes("--updateSnapshot")
    ? ["--watch"]
    : [];

require("../runner").run([...watch, ...args]);
