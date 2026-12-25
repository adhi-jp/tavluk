// Write the notices of the crates and npm packages in the installer: node tools/licenses.mjs [--check]
// Needs node_modules and the crates of Cargo.lock on this PC. Uses no network.
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, readdirSync, realpathSync, writeFileSync } from "node:fs";
import { dirname, join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const target = "x86_64-pc-windows-msvc";
const output = "src-tauri/resources/licenses/THIRD-PARTY.txt";

// Packages without a license file get the text of a package with the same license. Only the BSD text names
// a copyright holder, and it is the right one: alloc-stdlib and alloc-no-stdlib share one repository.
const standard = { MIT: "serde", "BSL-1.0": "error-code", "MPL-2.0": "cssparser", "BSD-3-Clause": "alloc-no-stdlib" };
// Copyright lines that only the repository has, from its LICENSE.
const copyright = {
  "webview2-com": "Copyright (c) 2021 Bill Avery",
  "webview2-com-sys": "Copyright (c) 2021 Bill Avery",
};

const compare = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
const read = (path) => readFileSync(path, "utf8").replace(/^\uFEFF/, "").replace(/\r\n?/g, "\n");
const squeeze = (text) => text.replace(/\s+/g, " ").trim();
const files = (dir) =>
  readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const path = join(dir, entry.name);
    return entry.isDirectory() ? (entry.name === "node_modules" ? [] : files(path)) : [path];
  });

function crates() {
  const args = ["metadata", "--offline", "--locked", "--format-version", "1", "--filter-platform", target];
  const metadata = JSON.parse(
    execFileSync("cargo", args, { cwd: join(root, "src-tauri"), encoding: "utf8", maxBuffer: 1 << 28 }),
  );
  const packages = new Map(metadata.packages.map((item) => [item.id, item]));
  const nodes = new Map(metadata.resolve.nodes.map((item) => [item.id, item]));
  const found = new Set([metadata.resolve.root]);
  for (const id of found) {
    const macro = packages.get(id).targets.some((item) => item.kind.includes("proc-macro"));
    if (macro) continue;
    for (const { pkg, dep_kinds } of nodes.get(id).deps) {
      if (!dep_kinds.some((item) => item.kind === null)) continue;
      const { targets, license } = packages.get(pkg);
      // A macro runs only in the compiler, but the code that an MPL macro writes comes from its source.
      if (targets.some((item) => item.kind.includes("proc-macro")) && !/MPL/.test(license)) continue;
      found.add(pkg);
    }
  }
  found.delete(metadata.resolve.root);
  return [...found].map((id) => {
    const { name, version, license, authors, manifest_path } = packages.get(id);
    return {
      name, version, license, authors,
      dir: dirname(manifest_path),
      source: `https://crates.io/crates/${name}/${version}`,
      download: `https://crates.io/api/v1/crates/${name}/${version}/download`,
      notices: [],
    };
  });
}

/** Follows the imports of the page. It keeps code that the bundler may still drop. */
function modules() {
  const conditions = new Set(["browser", "import", "module", "production", "default"]);
  const choose = (value) => {
    if (typeof value !== "object" || value === null) return value;
    for (const key in value) {
      const chosen = conditions.has(key) && choose(value[key]);
      if (chosen) return chosen;
    }
  };
  const lookup = (map, key) => {
    if (key in map) return choose(map[key]);
    for (const pattern in map) {
      const [start, end] = pattern.split("*");
      if (end !== undefined && key.startsWith(start) && key.endsWith(end)) {
        return choose(map[pattern])?.replaceAll("*", key.slice(start.length, key.length - end.length));
      }
    }
  };
  const above = (from, name) => {
    for (let dir = from; dir !== dirname(dir); dir = dirname(dir)) {
      if (existsSync(join(dir, name))) return join(dir, name);
    }
    throw new Error(`${name} not found. Run pnpm install --frozen-lockfile.`);
  };
  const resolve = (name, from) => {
    if (name.startsWith(".")) return join(dirname(from), name);
    if (name.startsWith("#")) {
      const manifest = above(dirname(from), "package.json");
      return join(dirname(manifest), lookup(JSON.parse(read(manifest)).imports, name));
    }
    const [, id, rest] = /^((?:@[^/]+\/)?[^/]+)(.*)$/.exec(name);
    const dir = realpathSync(above(dirname(from), join("node_modules", id)));
    const manifest = JSON.parse(read(join(dir, "package.json")));
    const path = manifest.exports
      ? lookup(typeof manifest.exports === "string" ? { ".": manifest.exports } : manifest.exports, `.${rest}`)
      : rest || manifest.module || manifest.main;
    if (!path) throw new Error(`${name} not found from ${relative(root, from)}`);
    return join(dir, path);
  };
  const imports = (path) => {
    const code = read(path).replace(/\/\*[^]*?\*\//g, "").replace(/^\s*\/\/.*$/gm, "");
    const statement =
      /(?:^|[;}>\s])(?:(?:import|export)\s*(?!type\b)[^'"();]*?\bfrom\s*|import\s*\(?\s*)(["'])([^"'\n]+)\1/g;
    return [...code.matchAll(statement)].map((match) => match[2]);
  };

  const found = new Map();
  const seen = new Set();
  // The Svelte compiler adds these to each component.
  const queue = ["svelte/internal/client", "svelte/internal/disclose-version"].map((name) =>
    resolve(name, join(root, "src/main.ts")),
  );
  for (const path of files(join(root, "src")).filter((path) => /\.(ts|svelte)$/.test(path))) {
    queue.push(...imports(path).filter((name) => !name.startsWith(".")).map((name) => resolve(name, path)));
  }
  for (const path of queue) {
    if (seen.has(path) || path.endsWith(".d.ts")) continue;
    seen.add(path);
    const manifest = JSON.parse(read(join(owner(path), "package.json")));
    const { name, version, license } = manifest;
    if (!found.has(name)) {
      found.set(name, {
        name, version, license,
        authors: [manifest.author?.name ?? manifest.author].filter(Boolean),
        dir: owner(path),
        source: `https://www.npmjs.com/package/${name}/v/${version}`,
        notices: [],
      });
    }
    // Bundled files carry notices of their own origin in the comments at the top.
    const head = /^(?:\s*\/\*[^]*?\*\/)*/.exec(read(path))[0].trim();
    if (/copyright/i.test(head)) found.get(name).notices.push(head);
    if (/\.m?js$/.test(path)) queue.push(...imports(path).map((name) => resolve(name, path)));
  }
  return [...found.values()];
}

/** The folder of the package itself: some packages have further package.json files inside. */
function owner(path) {
  const parts = path.split(sep);
  const start = parts.lastIndexOf("node_modules") + 1;
  return parts.slice(0, start + (parts[start].startsWith("@") ? 2 : 1)).join(sep);
}

function collect(item) {
  if (!item.license) throw new Error(`${item.name} ${item.version} names no license.`);
  const texts = files(item.dir)
    .map((path) => ({ name: relative(item.dir, path).split(sep).join("/"), path }))
    .filter(({ name }) => /^(un)?licen[cs]e|^copying|^notice|^copyright|^authors/i.test(name.split("/").at(-1)))
    .filter(({ name }) => !/\.(rs|[cm]?[jt]s|html)$/.test(name))
    .sort((a, b) => compare(a.name, b.name))
    .map(({ name, path }) => ({ name, text: read(path).replace(/^\n+|\s+$/g, "") }));
  // With a choice that includes MIT, the texts of the other licenses are not needed.
  const choice = /\bMIT\b/.test(item.license) && /\bOR\b|\//.test(item.license);
  const mit = texts.some(({ name, text }) => !name.includes("/") && !/third/i.test(name) && isMit(text));
  const other = ({ name }) => choice && mit && /^(unlicense|licen[cs]e[-_.](apache|zlib|0bsd))/i.test(name);
  const kept = texts.filter((file) => !other(file)).map(({ text }) => text);
  const lines = texts.filter(other).flatMap(({ text }) =>
    text.split("\n").map(squeeze).filter((line) => /^Copyright (?![[{]yyyy)/.test(line)),
  );
  item.extra = [...new Set(lines)].filter((line) => !kept.some((text) => squeeze(text).includes(line)));
  item.missing = texts.length === 0;
  item.texts = [...kept, ...item.notices];
}
const isMit = (text) => squeeze(text).includes("Permission is hereby granted, free of charge, to any person");

function render(sections) {
  const all = sections.flatMap(([, items]) => items);
  all.forEach(collect);
  for (const item of all.filter((item) => item.missing)) {
    const model = all.find(({ name }) => name === standard[item.license]);
    if (!model?.texts.length) throw new Error(`${item.name} ${item.version} has no license file (${item.license}).`);
    item.texts.unshift(model.texts[0]);
  }
  const numbers = new Map();
  for (const item of all) {
    for (const text of item.texts) {
      const key = squeeze(text);
      if (!numbers.has(key)) numbers.set(key, { number: numbers.size + 1, text, users: new Set() });
      numbers.get(key).users.add(`${item.name} ${item.version}`);
    }
  }

  const line = "=".repeat(80);
  const out = [
    "Third-party components of Tavluk",
    "",
    "Tavluk contains the components below. Each entry gives the license that the component names, its source",
    "and the numbers of the texts that apply. The texts follow the lists.",
    "",
    "Other files next to this one:",
    "  RUST-STANDARD-LIBRARY.html  Rust standard library, https://github.com/rust-lang/rust",
    "  WEBVIEW2-LOADER.txt         WebView2 loader, https://www.nuget.org/packages/Microsoft.Web.WebView2",
    "  TINY-INFLATE.txt            tiny-inflate in @xterm/addon-unicode-graphemes, https://github.com/foliojs/tiny-inflate",
    "  UNICODE-TRIE.txt            unicode-trie in the same package, https://github.com/foliojs/unicode-trie",
    "  NSIS.txt                    Installer and uninstaller, source code: https://nsis.sourceforge.io",
    "  NSIS-TAURI-UTILS.txt        Plugin of the installer, https://github.com/tauri-apps/nsis-tauri-utils",
    "ConPTY has its license in ..\\conpty\\LICENSE.txt.",
  ];
  for (const [title, items] of sections) {
    out.push("", line, title, line);
    for (const item of items) {
      out.push("", `${item.name} ${item.version}`, `  License: ${item.license}`, `  Source: ${item.source}`);
      if (/MPL/.test(item.license)) {
        out.push(`  The unmodified source code of exactly this version is available at ${item.download}`);
      }
      if (item.missing) {
        out.push("  The package has no license file. The text is the standard text of its license.");
        if (item.authors.length) out.push(`  Authors: ${item.authors.join(", ")}`);
        if (copyright[item.name]) out.push(`  ${copyright[item.name]}`);
      }
      out.push(...item.extra.map((text) => `  ${text}`));
      out.push(`  Texts: ${[...new Set(item.texts.map((text) => numbers.get(squeeze(text)).number))].join(", ")}`);
    }
  }
  for (const { number, text, users } of numbers.values()) {
    out.push("", line, `Text ${number}`, `For: ${[...users].join(", ")}`, line, "", text);
  }
  return { text: `${out.join("\n")}\n`, count: numbers.size };
}

const sort = (items) => items.sort((a, b) => compare(a.name, b.name) || compare(a.version, b.version));
const path = join(root, output);
try {
  const sections = [
    ["Rust crates", sort(crates())],
    ["npm packages in the page", sort(modules())],
  ];
  const { text, count } = render(sections);
  if (process.argv.includes("--check")) {
    if (!existsSync(path) || readFileSync(path, "utf8") !== text) {
      throw new Error(`${output} does not match the lockfiles. Run node tools/licenses.mjs and commit the file.`);
    }
  } else {
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, text);
  }
  console.log(`${sections.map(([title, items]) => `${title}: ${items.length}`).join(", ")}, texts: ${count}`);
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
