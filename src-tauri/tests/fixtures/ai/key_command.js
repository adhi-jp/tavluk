
const [count, mode, data] = process.argv.slice(1);
const { key, privateDetail, multipleLines, otherKey, paddedKey } = JSON.parse(data);
const fs = require("node:fs");
fs.appendFileSync(count, "x");
switch (mode) {
  case "fail":
    console.log(key);
    console.error(privateDetail);
    process.exitCode = 19;
    break;
  case "empty": break;
  case "exit": process.exitCode = 124; break;
  case "two": console.log(multipleLines); break;
  case "hang": setInterval(() => {}, 1000); break;
  case "wait": {
    const timer = setInterval(() => {
      if (!fs.existsSync(count + ".ready")) return;
      clearInterval(timer);
      console.log(key);
    }, 10);
    break;
  }
  case "slow": setTimeout(() => console.log(key), 850); break;
  case "other": console.log(otherKey); break;
  default: console.log(paddedKey);
}
