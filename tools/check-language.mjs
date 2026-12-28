import { readdirSync, readFileSync, realpathSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const modulePath = realpathSync(fileURLToPath(import.meta.url));
const require = createRequire(modulePath);
const ts = require("typescript");
const { parse } = require("svelte/compiler");
const product = require("../package.json").name.toLowerCase();

const japaneseLetters = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\uff66-\uff9f]/u;
const japanesePunctuation = /[\u3000-\u303f\u30fb\u30fc\uff01-\uff0f\uff1a-\uff20\uff3b-\uff40\uff5b-\uff65]/u;
const humanFields = /^(?:alt|aria-(?:description|label|placeholder|roledescription|valuetext)|aria(?:Description|Label|Placeholder|RoleDescription|ValueText)|caption|description|innerText|label|message|placeholder|subtitle|textContent|title|tooltip)$/;
const componentText = /^(?:body|heading)$/;
const namedTest = /^(?:describe|it|suite|test)$/;
const diagnosticCall = /(?:^|\.)(?:Error|RangeError|TypeError|alert|confirm|prompt|showToast|toThrow|toThrowError)$|^console\.(?:error|warn)$/;

function isMachineData(value, humanText) {
  // TOML and Git configuration records can have adjacent words.
  const lines = value.trim().replace(/\\"/g, '"').replace(/\\r\\n|\\n|\\r/g, "\n")
    .split("\n").map(line => line.trim()).filter(Boolean);
  const configRow = /^(?:#\s*)?(?:\[\[?(?:[\w.-]+|"[^"]+"|'[^']+')+\]\]?|\[[\w.-]+[ \t]+"[^"]+"\]|[\w.-]+\s*=.*)$/;
  if (!humanText && lines.some(line => configRow.test(line)) && lines.every(line =>
    configRow.test(line) || /^#|^\\$|^\{\w+\}$/.test(line)
  )) return true;
  if (value.trim() === "(Esc)") return true;
  if (/^(?:[A-Za-z]:[\\/]|\\\\|Software\\)[^"'\n]*$/.test(value)) return true;
  if (/^(?:Env:[\w ()-]+|%[A-Za-z_][\w ()-]*%)$/.test(value)) return true;
  if (/^(?:mcp (?:claude|codex(?:-wsl)?|\{\w+\})(?: [\w{}:-]+){0,3}|(?:go|woken) (?:\{\w+\}|\d+) [\w-]+)$/.test(value)) return true;
  if (/^HTTP\/\d\.\d [^\n\\]+(?:\\r\\n|\r?\n)/.test(value)) return true;
  if (/^authorization: (?:bearer|basic) (?:\{\w+\}|[\w.+/=-]+)$/i.test(value)) return true;
  if (/^(?:untrusted comment: minisign public key:|untrusted comment: signature from tauri secret key)(?: [A-F0-9]+)?(?:\\n|\n)[\s\S]+$/.test(value)) return true;
  if (!humanText && /^[.#][\w-]+(?:[.#][\w-]+|\s+[\w.*#.:>+~\[\]="-]+|,\s*[.#][\w-]+)*$/.test(value) &&
      (!/\s/.test(value) || /[.#:>+~\[]/.test(value.slice(1)))) return true;
  if (/^(?:[\w-]+="[^"]*"\s*)+$/.test(value)) return true;
  if (/^\d+ \d+ \d+:\d+ (?:[^\s]+ ){3}- \w+\s/.test(value) || /^:[0-7]+ [0-7]+ [0-9a-f]+ [0-9a-f]+ [A-Z]\d*\\0/.test(value)) return true;
  return /^diff --git \S+ \S+$/.test(value);
}

function isJapanese(value) {
  return japaneseLetters.test(value) || japanesePunctuation.test(value);
}

function languageKind(value, humanText) {
  if (isJapanese(value)) return "language/japanese";
  if (isMachineData(value, humanText) || value.trim().toLowerCase() === product) return;

  const prose = value
    .replace(/https?:\/\/[^\s"'`]+/g, " ")
    .replace(/\$?\{[\w:?.<>!]*\}/g, " ")
    .replace(/\\(?:x[0-9a-f]{2}|u[0-9a-f]{4}|[nrtbe0])/gi, " ")
    .replace(/(?:^|\s)(?:--?[\w-]+|[\w-]*\.[\w-][\w.-]*)(?=\s|$)/g, " ")
    .replace(/(?:^|\s)[\w.-]*(?:[\\/$=][^\s"'`]*|:[^\s"'`]+)(?=\s|$|["'`])/g, " ");
  if (humanText && /(?<![\w%-])[A-Za-z]{2,}(?![\w-])/.test(prose)) return "language/english";
  const generic = prose.replace(/(?:^|\s)[\w.-]+:(?=\s|$)/g, " ");
  if (/\b[A-Za-z]{2,}(?:['’][A-Za-z]+)?[ \t\n]+(?:[AaIi][ \t\n]+)?[A-Za-z]{2,}\b/.test(generic)) {
    return "language/english";
  }
}

function textOfTemplate(node) {
  return [node.head.text, ...node.templateSpans.map(span => span.literal.text)].join(" ");
}

function isTestName(node) {
  const call = node.parent;
  if (!call || !ts.isCallExpression(call) || call.arguments[0] !== node) return false;
  let callee = call.expression;
  while (true) {
    if (ts.isPropertyAccessExpression(callee)) callee = callee.expression;
    else if (ts.isCallExpression(callee)) callee = callee.expression;
    else break;
  }
  return ts.isIdentifier(callee) && namedTest.test(callee.text);
}

const machineNotePattern = /\/\* language:machine\(([^()\r\n]*)\) \*\/\s*$/;

function machineNote(trivia) {
  // Name the protocol or external identifier at the individual literal.
  const reason = machineNotePattern.exec(trivia)?.[1].trim() ?? "";
  return /[ \t]/.test(reason) && /[A-Za-z]{3,}/.test(reason);
}

function assignedField(parent, value) {
  if ((ts.isPropertyAssignment(parent) || ts.isVariableDeclaration(parent) ||
       ts.isPropertyDeclaration(parent)) && parent.initializer === value) {
    const name = ts.isComputedPropertyName(parent.name) ? parent.name.expression : parent.name;
    return name.text ?? "";
  }
  if (ts.isBinaryExpression(parent) && parent.right === value &&
      parent.operatorToken.kind === ts.SyntaxKind.EqualsToken) {
    const { left } = parent;
    if (ts.isPropertyAccessExpression(left)) return left.name.text;
    if (ts.isIdentifier(left)) return left.text;
    if (ts.isElementAccessExpression(left) && ts.isStringLiteralLike(left.argumentExpression)) {
      return left.argumentExpression.text;
    }
  }
  return "";
}

function passesTextThrough(parent, value, ast) {
  if (ts.isParenthesizedExpression(parent) || ts.isAsExpression(parent)) return true;
  if (ts.isConditionalExpression(parent)) return parent.whenTrue === value || parent.whenFalse === value;
  if (ts.isBinaryExpression(parent)) {
    const { kind } = parent.operatorToken;
    return kind === ts.SyntaxKind.PlusToken || kind === ts.SyntaxKind.BarBarToken ||
      kind === ts.SyntaxKind.QuestionQuestionToken ||
      (kind === ts.SyntaxKind.AmpersandAmpersandToken && parent.right === value);
  }
  return ts.isCallExpression(parent) && parent.arguments[0] === value &&
    /^\$state(?:\.raw)?$/.test(parent.expression.getText(ast));
}

function typescript(source, file, report) {
  const ast = ts.createSourceFile(file, source, ts.ScriptTarget.Latest, true);
  const testSource = /(?:^|[\\/])tests[\\/]|\.(?:test|spec)\.[cm]?[jt]sx?$/.test(file);
  function visit(node) {
    if (ts.isStringLiteralLike(node) || ts.isTemplateExpression(node)) {
      const value = ts.isTemplateExpression(node) ? textOfTemplate(node) : node.text;
      if (testSource && isTestName(node) && !isJapanese(value)) {
        ts.forEachChild(node, visit);
        return;
      }
      let context = node;
      let parent = context.parent;
      while (passesTextThrough(parent, context, ast)) {
        context = parent;
        parent = context.parent;
      }
      const callee = (ts.isCallExpression(parent) || ts.isNewExpression(parent)) && parent.arguments?.[0] === context
        ? parent.expression.getText(ast)
        : "";
      const field = assignedField(parent, context);
      const attribute = ts.isCallExpression(parent) && ts.isPropertyAccessExpression(parent.expression) &&
        parent.expression.name.text === "setAttribute" && parent.arguments[1] === context &&
        ts.isStringLiteralLike(parent.arguments[0]) ? parent.arguments[0].text : "";
      const humanText = humanFields.test(field) || humanFields.test(attribute) || diagnosticCall.test(callee);
      const trivia = source.slice(node.getFullStart(), node.getStart(ast));
      report(node.getStart(ast), value, humanText, machineNote(trivia));
    }
    // Delimiters in character classes are part of the grammar being parsed.
    if (ts.isRegularExpressionLiteral(node) && japaneseLetters.test(node.text)) {
      report(node.getStart(ast), node.text, false);
    }
    if (ts.isIdentifier(node) && japaneseLetters.test(node.text)) {
      report(node.getStart(ast), node.text, false);
    }
    ts.forEachChild(node, visit);
  }
  visit(ast);
}

function markup(source, file, report) {
  const ast = parse(source, { filename: file, modern: true });
  const seen = new WeakSet();

  function visit(node, textVisible = false) {
    if (Array.isArray(node)) {
      node.forEach(child => visit(child, textVisible));
      return;
    }
    if (!node || typeof node !== "object" || seen.has(node)) return;
    seen.add(node);
    if (node.type === "Comment" || node.type === "StyleSheet") return;
    if (node.type === "Attribute") {
      visit(node.value, humanFields.test(node.name) || componentText.test(node.name));
      return;
    }
    if (node.type === "Text") {
      if (textVisible || isJapanese(node.data)) report(node.start, node.data, textVisible);
      return;
    }
    if (node.type === "ExpressionTag") {
      visit(node.expression, textVisible);
      return;
    }
    if (node.type === "ConditionalExpression") {
      visit(node.test);
      visit(node.consequent, textVisible);
      visit(node.alternate, textVisible);
      return;
    }
    if (node.type === "LogicalExpression" || node.type === "BinaryExpression" && node.operator === "+") {
      visit(node.left, textVisible && node.operator !== "&&");
      visit(node.right, textVisible);
      return;
    }
    if (node.type === "Fragment") {
      node.nodes.forEach(child => visit(child, true));
      return;
    }
    if (node.type === "Property") {
      visit(node.key);
      const name = node.key.name ?? node.key.value;
      visit(node.value, humanFields.test(name) || componentText.test(name));
      return;
    }
    if (node.type === "CallExpression" || node.type === "NewExpression") {
      const callee = source.slice(node.callee.start, node.callee.end);
      visit(node.callee);
      node.arguments.forEach((argument, index) => visit(argument, index === 0 && diagnosticCall.test(callee)));
      return;
    }
    if (node.type === "Identifier" && japaneseLetters.test(node.name)) report(node.start, node.name, false);
    if (node.type === "Literal" && typeof node.value === "string") {
      report(node.start, node.value, textVisible);
    }
    if (node.type === "TemplateLiteral") {
      report(node.start, node.quasis.map(quasi => quasi.value.cooked ?? quasi.value.raw).join(" "), textVisible);
    }
    for (const child of Object.values(node)) visit(child);
  }
  visit(ast.fragment);
  if (ast.css) {
    css(source.slice(ast.css.start, ast.css.end), (offset, ...rest) => report(ast.css.start + offset, ...rest));
  }
  for (const block of [ast.instance, ast.module]) {
    if (!block) continue;
    const { start, end } = block.content;
    typescript(source.slice(start, end), "component.ts", (offset, ...rest) => report(start + offset, ...rest));
  }
}

function rust(source, report) {
  const tokens = /\/\/[^\n]*|\/\*|(?:br|cr|r)(?<hashes>#{0,255})"[\s\S]*?"\k<hashes>|(?:[bc])?"(?:\\[\s\S]|[^"\\])*"|(?:b)?'(?:\\(?:u\{[0-9a-fA-F_]+\}|x[0-9a-fA-F]{2}|.)|[^'\\\n])'|(?<identifier>[\p{XID_Start}_][\p{XID_Continue}]*)/gu;
  let lastLiteralEnd = 0;
  for (let token; (token = tokens.exec(source));) {
    const value = token[0];
    if (value.startsWith("//")) continue;
    if (value === "/*") {
      const comments = /\/\*|\*\//g;
      comments.lastIndex = tokens.lastIndex;
      let depth = 1;
      for (let comment; depth && (comment = comments.exec(source));) {
        depth += comment[0] === "/*" ? 1 : -1;
      }
      tokens.lastIndex = depth ? source.length : comments.lastIndex;
      continue;
    }
    if (token.groups.identifier) {
      if (japaneseLetters.test(value)) report(token.index, value, false);
      continue;
    }
    const start = value.search(/["']/);
    const end = value.length - (token.groups.hashes?.length ?? 0) - 1;
    const inner = value.slice(start + 1, end);
    const decoded = token.groups.hashes === undefined
      ? inner.replace(/\\u\{([0-9a-fA-F_]+)\}/g, (_, code) => String.fromCodePoint(Number.parseInt(code.replaceAll("_", ""), 16)))
      : inner;
    const prefix = source.slice(lastLiteralEnd, token.index);
    lastLiteralEnd = tokens.lastIndex;
    const machine = machineNote(prefix);
    const context = prefix.replace(machineNotePattern, "");
    const humanText = /\b(?:panic|eprint(?:ln)?|bail|anyhow)!\(\s*$|\.(?:expect|expect_err)\(\s*$/.test(context) ||
      (!machine && /\bErr\(\s*$/.test(context));
    const generatedCode = /^(?:(?:\{visibility\}\s+|pub\s+)?(?:mod|const|fn)\s+(?:\{\w+\}|\w+)[\s(:]|\)\s*->\s*\w+\s+\{\{)/.test(decoded.trim()) && /(?:\{\w+\}|\{\{)/.test(decoded);
    if (!humanText && generatedCode) {
      // Keep offsets while unescaping quotes inside a generated Rust template.
      const code = token.groups.hashes === undefined ? decoded.replace(/\\(["'])/g, " $1") : decoded;
      rust(code, (offset, ...rest) => report(token.index + start + 1 + offset, ...rest));
      continue;
    }

    const program = !humanText && embeddedProgram(decoded);
    if (program) {
      const scan = program === ".js" ? typescript : script;
      scan(decoded, program, (offset, ...rest) => report(token.index + start + 1 + offset, ...rest));
    } else {
      const formatProse = /\bformat!\(\s*$/.test(context) &&
        /(?:\}\s+[A-Za-z]{2,}\b|\b[A-Za-z]{2,}\s+\{|\b[A-Za-z]{2,}\s+[A-Za-z]{2,}[.,:!?]\s+\{)/.test(decoded);
      report(token.index, decoded, humanText || (!machine && formatProse), machine);
    }
  }
}

function embeddedProgram(value) {
  const text = value.trim();
  if (/^(?:const|let)\s+[\w$]+\s*=\s*(?:require|process)\b/.test(text)) return ".js";
  if (/^(?:\$\w+(?::\w+)?\s*=|&\s+\$\w+:|(?:function|filter)\s+[\w:-]+\s*\{|(?:Set|Remove|Join|Start|Get)-\w+\s)/.test(text)) return ".ps1";
  if (/^(?:#!\/(?:usr\/bin\/env |bin\/)(?:ba)?sh\b|set -(?:e|u)[a-z]*\s|\w+=\S+\n|(?:cd|unset|unalias|alias|exec|shopt)\s[^\n;]+(?:[\n;]|$)|if\s+.+\s&&\s\(\(|\[.*\]\s*(?:&&|\|\|))/.test(text)) return ".sh";
  if (/^export\s+(?:-p(?=\s|$)|[A-Za-z_]\w*=|(?:[A-Z_][A-Z0-9_]*(?:\s+[A-Z_][A-Z0-9_]*)*|\w+)(?=[;\n]|$))/.test(text)) return ".sh";
  // These shell invocations carry command syntax. Scan quoted arguments recursively.
  if (/^[([]?(?:bash|shopt|codex|pnpm|git|touch|mkdir|ln|cmd\.exe)\s+[-/][\w-]/i.test(text)) return ".sh";
  if (/^(?:git\s+status(?=$|\s+[-|;&><])|pnpm\s+run\b|echo\s+\S+\s+[>|])/.test(text)) return ".sh";
  const invocation = text.match(/^(?:git\s+(?:init|merge)|codex\s+(?:resume|queue|exec|review|mcp|remote-control|one))(?=$|[\s;|&])([\s\S]*)$/);
  if (invocation) {
    const args = invocation[1];
    if (/^\s*\S*$|^\s*[^\s;]*\s*;|(?:^|\s)(?:["'$`]|--?[\w-]+)|[|&<>]/.test(args)) return ".sh";
  }
  if (/^(?:\[\s|\()\S*.*(?:[|&;]|\\*[$])/.test(text)) return ".sh";
  return undefined;
}

const nsisQuotes = /"(?:\$\\["'`]|[^"])*"|'(?:\$\\["'`]|[^'])*'|`(?:\$\\["'`]|[^`])*`/;
const nsisComments = /[;#][^\r\n]*|\/\*[\s\S]*?\*\//;

function script(source, file, report) {
  const extension = file.startsWith(".") && !file.includes("/") ? file : extname(file);
  const nsis = extension === ".nsh" || extension === ".nsi";
  const bash = [".sh", ".bash", ".yml", ".yaml"].includes(extension);
  const powershell = extension === ".ps1" || extension === ".yml" || extension === ".yaml";
  // Treat the BOM as trivia without moving reported columns.
  if (nsis || extension === ".ps1") source = source.replace(/^\uFEFF/, " ");
  const quotes = extension === ".ps1"
    ? /'(?:''|[^'])*'|"(?:(?:`[\s\S]|"")|[^"])*"/
    : extension === ".py"
      ? /'{3}[\s\S]*?'{3}|"{3}[\s\S]*?"{3}|'(?:\\[\s\S]|[^'\\])*'|"(?:\\[\s\S]|[^"\\])*"/
      : nsis
        ? nsisQuotes
        : /\$'(?:\\[\s\S]|[^'\\])*'|'[^']*'|"(?:\\[\s\S]|[^"\\])*"/;
  const heredocStart = /(?<!<)<<(?!<)(?<stripTabs>-?)[ \t]*(?:(?<delimiterQuote>['"])(?<quotedDelimiter>[A-Za-z_]\w*)\k<delimiterQuote>|(?<delimiter>[A-Za-z_]\w*))[^\r\n]*\r?\n/;
  const hereString = /@(?<hereQuote>['"])\r?\n(?<hereBody>[\s\S]*?)^\k<hereQuote>@/;
  const alternatives = [nsis
    ? `(?<comment>${nsisComments.source})`
    : /(?<comment>^[ \t]*#[^\n]*|[ \t]+#[^\n]*)/.source];
  if (bash) alternatives.push(/\\[\\'"]/.source, heredocStart.source);
  if (powershell) alternatives.push(hereString.source);
  alternatives.push(quotes.source);
  const tokens = new RegExp(alternatives.join("|"), "gm");
  const withoutLiterals = source.split("");
  function reportLines(value, start, humanText) {
    if (!isJapanese(value) && isMachineData(value, false)) return;
    let position = start;
    for (const line of value.split("\n")) {
      report(position, line, humanText);
      position += line.length + 1;
    }
  }
  for (let token; (token = tokens.exec(source));) {
    const quoted = token[0].trimStart();
    const lineStart = source.lastIndexOf("\n", token.index - 1) + 1;
    const prefix = source.slice(lineStart, token.index);
    const delimiter = token.groups?.quotedDelimiter ?? token.groups?.delimiter;
    if (delimiter) {
      const end = new RegExp("^" + (token.groups.stripTabs ? "\\t*" : "") + delimiter + "\\r?$", "gm");
      end.lastIndex = tokens.lastIndex;
      const close = end.exec(source);
      if (close) {
        const start = tokens.lastIndex;
        const body = source.slice(start, close.index);
        const program = embeddedProgram(body);
        if (program === ".sh" || /^[ \t]*(?:(?:if|while)\s+)?\[\[.*(?:\$|&&|\|\|)|^[ \t]*(?:\.\s+"\$|case\s+\$.*\bin\s*$)/m.test(body)) {
          script(body, ".sh", (offset, ...rest) => report(start + offset, ...rest));
        } else {
          reportLines(body, start, /(?:^|[;|])\s*cat\s*$/.test(prefix) && !quoted.includes(">"));
        }
        tokens.lastIndex = end.lastIndex;
      }
    } else if (token.groups?.hereBody !== undefined) {
      reportLines(token.groups.hereBody, source.indexOf("\n", token.index) + 1,
        /\bWrite-(?:Error|Host|Information|Warning)\b[^"'`]*$/i.test(prefix));
    } else if (!token.groups?.comment && !(bash && quoted.startsWith("\\"))) {
      const marker = quoted.startsWith("'".repeat(3)) || quoted.startsWith('"'.repeat(3))
        ? 3
        : quoted.startsWith("$'") ? 2 : 1;
      const value = quoted.slice(marker, marker === 3 ? -3 : -1);
      const humanText = /\b(?:throw|Write-(?:Error|Host|Information|Warning)|MessageBox|LangString)\b[^"'`]*$/i.test(prefix) ||
        (extension === ".py" && /\b(?:SystemExit\(|(?:description|epilog|help)\s*=)\s*(?:[fr])?$/.test(prefix)) ||
        (nsis && /!define\s+\w*(?:MESSAGE|MSG|PROMPT|TITLE|LABEL|DESCRIPTION)\w*\s*$/i.test(prefix));
      const windowsPath = extension === ".ps1" &&
        /^[\w.-]+(?:\\[\w.-]+)+$/.test(value) && /\bJoin-Path\b/.test(prefix);
      const moduleDoc = extension === ".py" && marker === 3 && prefix === "" &&
        source.slice(0, token.index).split("\n").every(line => !line.trim() || line.trimStart().startsWith("#")) &&
        !/\b__doc__\b/.test(source.slice(tokens.lastIndex));
      const shellSyntax = /^(?:echo|printf|set|export|bash)\s+(?:[$'"]|--?\w)/.test(value.trim()) ||
        /^bash ([\w.-]+\.bash)(?:[\s;]|$)/.test(value.trim());
      let commandStart = lineStart;
      while (bash && commandStart > 0) {
        const previousLine = source.lastIndexOf("\n", commandStart - 2) + 1;
        if (!/\\\r?$/.test(source.slice(previousLine, commandStart - 1))) break;
        commandStart = previousLine;
      }
      const command = source.slice(commandStart, token.index).replace(/\\\r?\n/g, " ");
      const commandCode = withoutLiterals.slice(commandStart, token.index).join("").replace(/\\\r?\n/g, " ");
      const jqProgram = /(?:^|[\s(|;&])(?:[^\s]*\/)?jq[ \t][^;|&]*$/.test(commandCode) &&
        !/--(?:arg|argjson|rawfile|slurpfile)\s+\w+\s*$/.test(command);
      const jqExpression = (jqProgram &&
        /(?:^\s*[{."(]|\b(?:def|select|any|map|error)\b|\.\w+\s*(?:==|and|\|)|\$\w+\s*,)/.test(value)) ||
        /^\s*\.\w+\s+(?:and|or)\s+\./.test(value);
      const program = !humanText && (embeddedProgram(value) || (shellSyntax && ".sh"));
      if (jqExpression) {
        for (const literal of value.matchAll(/"(?:\\[\s\S]|[^"\\])*"/g)) {
          const before = value.slice(0, literal.index);
          const field = before.match(/(?:^|[{,])\s*"?([\w-]+)"?\s*:\s*$/)?.[1];
          const text = workflowScalar(literal[0]).value;
          report(token.index + marker + literal.index, text, humanFields.test(field) || /\berror\(\s*$/.test(before));
        }
      } else if (program && program !== ".js") {
        script(value, program, (offset, ...rest) => report(token.index + marker + offset, ...rest));
      } else if (!moduleDoc && !windowsPath) {
        report(token.index, value, humanText);
      }
    }
    for (let index = token.index; index < tokens.lastIndex; index++) {
      if (withoutLiterals[index] !== "\n") withoutLiterals[index] = " ";
    }
  }
  let offset = 0;
  for (const line of withoutLiterals.join("").split("\n")) {
    const japanese = line.match(japaneseLetters) ?? line.match(japanesePunctuation);
    if (japanese) report(offset + japanese.index, japanese[0], false);
    const psOutput = powershell && line.match(/\bWrite-(?:Error|Host|Information|Warning)[ \t]+(?:-Object[ \t]+)?([A-Za-z][^;|>&]*)/i);
    const shellOutput = bash && line.match(/\b(?:echo|printf)[ \t]+([A-Za-z][^;|>&]*)/);
    const output = psOutput || shellOutput;
    if (output && !japanese) {
      report(offset + output.index, output[1], Boolean(psOutput));
    }
    offset += line.length + 1;
  }
}

function css(source, report) {
  const quoted = /"(?:\\[\s\S]|[^"\\])*"|'(?:\\[\s\S]|[^'\\])*'/;
  const comment = /\/\*[\s\S]*?\*\//;
  const value = new RegExp(comment.source + "|" + quoted.source, "g");
  const declaration = new RegExp("(?:^|[;{])(?:\\s|" + comment.source + ")*(?<property>content|--[\\w-]+)\\s*:\\s*(?<value>(?:" +
    comment.source + "|" + quoted.source + "|[^;'\"}])*)|" + comment.source, "g");
  for (const match of source.matchAll(declaration)) {
    if (!match.groups.property) continue;
    const start = match.index + match[0].length - match.groups.value.length;
    const font = /^--(?:[\w-]+-)?font(?:-[\w-]+)?$/.test(match.groups.property);
    for (const literal of match.groups.value.matchAll(value)) {
      if (literal[0].startsWith("/*")) continue;
      const text = literal[0].slice(1, -1)
        .replace(/\\([a-f\d]{1,6})(?:\r\n|[ \t\r\n\f])?/gi, (raw, code) => {
          const point = Number.parseInt(code, 16);
          return point <= 0x10ffff ? String.fromCodePoint(point) : raw;
        });
      if (!font || isJapanese(text)) report(start + literal.index, text, true);
    }
    const bare = match.groups.value.replace(value, match => match.replace(/[^\n]/g, " "));
    const japanese = bare.match(japaneseLetters) ?? bare.match(japanesePunctuation);
    if (japanese) report(start + japanese.index, japanese[0], false);
  }
}

function workflowScalar(source) {
  const quoted = source.match(/^('(?:[^']|'')*'|"(?:[^"\\]|\\.)*")(?:[ \t]+#.*)?$/)?.[1];
  if (quoted?.startsWith("'")) return { value: quoted.slice(1, -1).replaceAll("''", "'"), skip: 1 };
  if (quoted) {
    try {
      return { value: JSON.parse(quoted), skip: 1 };
    } catch {
      return { value: quoted.slice(1, -1), skip: 1 };
    }
  }
  return { value: source.replace(/(?:^|[ \t]+)#.*$/, "").trimEnd(), skip: 0 };
}

function workflow(source, file, report) {
  // Inspect shell, environment and action inputs. Job and step names are developer metadata.
  let offset = 0;
  const lines = source.split("\n").map(raw => {
    const line = { raw, text: raw.trimEnd(), offset };
    offset += raw.length + 1;
    return line;
  });
  const blockStyle = /^[|>](?:([1-9])[+-]?|[+-]([1-9])?)?(?:\s+#.*)?$/;

  function blockEnd(index, indentation) {
    let end = index + 1;
    while (end < lines.length &&
           (!lines[end].text || lines[end].text.search(/\S/) > indentation)) {
      end++;
    }
    return end;
  }

  function fieldValue(index, name, raw, start) {
    const block = blockStyle.test(raw);
    const end = block ? blockEnd(index, lines[index].text.search(/\S/)) : index + 1;
    const entries = lines.slice(index + 1, end);
    const firstContent = entries.find(line => line.text);
    const value = (block ? entries.map(line => line.text.trim()).join("\n") : workflowScalar(raw).value)
      .replace(/\$\{\{[\s\S]*?\}\}/g, " ");
    const position = firstContent ? firstContent.offset + firstContent.text.search(/\S/) : start;
    const humanText = /(?:^|[_-])(?:BODY|CAPTION|DESCRIPTION|HEADING|LABEL|MESSAGE|TITLE)(?:[_-]|$)/i.test(name);
    report(position, value, humanText);
    return end;
  }

  for (let index = 0; index < lines.length; index++) {
    const { text, offset } = lines[index];
    const entry = text.match(/^([ \t]*(?:-[ \t]+)?)(run|env|with):(?:[ \t]+(.*))?$/);
    if (!entry) continue;
    const [, indent, key, raw = ""] = entry;
    if (key === "run") {
      const style = raw.match(blockStyle);
      if (style) {
        const end = blockEnd(index, indent.length);
        const entries = lines.slice(index + 1, end);
        const declaredIndent = style[1] ?? style[2];
        const firstContent = entries.find(line => line.text);
        const padding = declaredIndent === undefined
          ? firstContent?.text.search(/\S/) ?? 0
          : indent.length + Number(declaredIndent);
        // YAML strips its own indentation before the shell reads a heredoc.
        const rows = entries.map(line => {
          const skip = Math.min(padding, line.raw.search(/[^ ]|$/));
          return { offset: line.offset + skip, text: line.raw.slice(skip) };
        });
        const shell = rows.map(line => line.text).join("\n");
        script(shell, file, (position, ...rest) => {
          const before = shell.slice(0, position);
          const row = rows[before.split("\n").length - 1];
          report(row.offset + position - before.lastIndexOf("\n") - 1, ...rest);
        });
        index = end - 1;
      } else {
        const { value, skip } = workflowScalar(raw);
        const start = offset + text.length - raw.length + skip;
        script(value, file, (position, ...rest) => report(start + position, ...rest));
      }
    } else if (!raw || raw.startsWith("#")) {
      const end = blockEnd(index, indent.length);
      for (let row = index + 1; row < end;) {
        const line = lines[row];
        const field = line.text.match(/^\s*([A-Za-z_][\w-]*):[ \t]+(.+)$/);
        row = field
          ? fieldValue(row, field[1], field[2], line.offset + line.text.length - field[2].length)
          : row + 1;
      }
      index = end - 1;
    }
  }
}

function installerArguments(value) {
  const references = /\$\$|\$\\.|(\$\{\w+\}|\$\(\w+\)|\$[A-Za-z_]\w*|\$\d)/g;
  return new Set([...value.matchAll(references)].map(match => match[1]).filter(Boolean));
}

const installerDirectory = "src-tauri/windows/";
const installerFile = installerDirectory + "installer.nsh";
const installerResourcePath = "i18n/strings.nsh";
const installerResourceFile = installerDirectory + installerResourcePath;
const installerLanguages = new Map([
  ["TAVLUK_LANG_ENGLISH", "1033"],
  ["TAVLUK_LANG_JAPANESE", "1041"],
]);

function nsisLines(source) {
  const tokens = new RegExp(`${nsisQuotes.source}|(?<comment>${nsisComments.source})`, "g");
  return source.replace(tokens, (token, comment) => comment ? comment.replace(/[^\r\n]/g, " ") : token)
    .split(/\r?\n/).map(line => line.trim());
}

function installerResource(source) {
  const findings = [];
  const languages = [...installerLanguages.keys()];
  const bootstrapText = new Set(["TAVLUK_LANGUAGE_TITLE", "TAVLUK_LANGUAGE_PROMPT"]);
  const buildDiagnostics = new Set([
    "TAVLUK_WRONG_LANGUAGE_HOOK", "TAVLUK_WRONG_RUNNING_CHECK", "TAVLUK_POSTINSTALL_MISSING",
  ]);
  const definitions = new Map();
  const entries = new Map();
  function invalid(code, line, value) {
    findings.push({ code, line, column: 1, value });
  }
  for (const [index, line] of nsisLines(source).entries()) {
    if (!line) continue;
    const definition = line.match(/^!define\s+(\w+)\s+(?:(\d+)|"((?:\$\\["'`]|[^"])*)")$/);
    if (definition) {
      const [, name, number, value] = definition;
      if (!definitions.has(name)) definitions.set(name, []);
      definitions.get(name).push({ number, line: index + 1 });
      if (number !== undefined) continue;
      if (bootstrapText.has(name)) {
        // The language picker appears before a locale has been selected.
        const [english, japanese] = value.split(/\s+\/\s+/);
        if (!/[A-Za-z]/.test(english) || !japaneseLetters.test(japanese ?? "")) {
          invalid("language/missing-installer-translation", index + 1, name);
        }
      } else if (!buildDiagnostics.has(name)) {
        const textField = /(?:^|_)(?:BODY|DESCRIPTION|HEADING|LABEL|MESSAGE|MSG|PROMPT|TITLE)(?:_|$)/i.test(name);
        const code = languageKind(value, textField);
        if (code) invalid(code, index + 1, value);
      }
      continue;
    }
    const match = line.match(/^LangString\s+(\w+)\s+\$\{(\w+)\}\s+"((?:\$\\["'`]|[^"])*)"$/);
    if (!match || !languages.includes(match[2])) {
      invalid("language/invalid-installer-resource", index + 1, line);
      continue;
    }
    const [, key, language, value] = match;
    if (!entries.has(key)) entries.set(key, new Map());
    const translations = entries.get(key);
    if (translations.has(language)) {
      invalid("language/duplicate-installer-translation", index + 1, key + ":" + language);
      continue;
    }
    translations.set(language, { line: index + 1, arguments: installerArguments(value) });
    if (!value.replace(/\$\\[rnt]/g, "").trim()) {
      invalid("language/empty-installer-translation", index + 1, key + ":" + language);
    } else if (japaneseLetters.test(value) !== (language === "TAVLUK_LANG_JAPANESE")) {
      invalid("language/wrong-installer-translation-language", index + 1, key + ":" + language);
    }
  }
  for (const [key, translations] of entries) {
    for (const language of languages) {
      if (!translations.has(language)) {
        invalid("language/missing-installer-translation", translations.values().next().value.line, key + ":" + language);
      }
    }
    const [english, japanese] = languages.map(language => translations.get(language));
    if (english && japanese && (english.arguments.size !== japanese.arguments.size ||
        [...english.arguments].some(argument => !japanese.arguments.has(argument)))) {
      invalid("language/mismatched-installer-arguments", japanese.line, key);
    }
  }
  return { findings: findings.sort((left, right) => left.line - right.line), definitions, entries };
}

export function checkInstallerContract(installer, resource) {
  const findings = [];
  function report(file, code, line, value) {
    findings.push({ file, code, line, column: 1, value });
  }
  if (installer === undefined) {
    report(installerFile, "language/missing-installer-file", 1, installerFile);
  }
  if (resource === undefined) {
    report(installerResourceFile, "language/missing-installer-file", 1, installerResourceFile);
    return findings;
  }

  const { findings: resourceFindings, definitions, entries } = installerResource(resource);
  findings.push(...resourceFindings.map(finding => ({ file: installerResourceFile, ...finding })));
  for (const [name, expected] of installerLanguages) {
    const declarations = definitions.get(name) ?? [];
    if (!declarations.length) {
      report(installerResourceFile, "language/missing-installer-language-id", 1, name);
    }
    for (const [index, { number, line }] of declarations.entries()) {
      if (index > 0) {
        report(installerResourceFile, "language/duplicate-installer-language-id", line, name);
      }
      if (number !== expected) {
        report(installerResourceFile, "language/invalid-installer-language-id", line, `${name}=${expected}`);
      }
    }
  }

  const seen = new Set();
  let resourceIncluded = false;
  for (const [index, line] of nsisLines(installer ?? "").entries()) {
    const include = line.match(/^!include[ \t]+(["'`]?)([^"'`]+)\1$/i);
    // Windows makensis cannot resolve forward slashes here, even for an absolute path.
    if (include?.[2] === "${__FILEDIR__}\\" + installerResourcePath.replaceAll("/", "\\")) {
      resourceIncluded = true;
    }
    for (const reference of installerArguments(line)) {
      if (seen.has(reference)) continue;
      seen.add(reference);
      const name = reference.slice(2, -1);
      if (reference.startsWith("$(tavluk") && !entries.has(name)) {
        report(installerFile, "language/missing-installer-translation", index + 1, name);
      }
      if (reference.startsWith("${TAVLUK_") && !installerLanguages.has(name) &&
          !definitions.get(name)?.some(({ number }) => number === undefined)) {
        report(installerFile, "language/missing-installer-definition", index + 1, name);
      }
    }
  }
  if (installer !== undefined && !resourceIncluded) {
    report(installerFile, "language/missing-installer-resource-include", 1, installerResourceFile);
  }
  return findings;
}

const braceArguments = /\{\{|\}\}|\{[^{}]*\}|[{}]/g;
const nodeFormatArguments = /%%|%[sdifjoOc]/g;
const shellFormatArguments = /%%|%s|%/g;
const escapedFormatArguments = new Set(["{{", "}}", "%%"]);

// Keys and format arguments used by the tool entry points and the release workflow.
const toolJsonCatalogs = {
  "release.en.json": {
    text: [
      "thresholdExceedsRelease", "outdatedLockfile", "updaterSettingsRequired", "useCargoVersion",
      "usePublicRepository", "updaterKeyRequired",
    ],
    pattern: braceArguments,
    templates: {
      unstableVersion: "{version!r}", unexpectedTag: "{version}", releaseExists: "{tag}", releaseDownloads: "{setup}",
    },
  },
  "licenses.en.json": {
    text: ["mitPermissionMarker", "defaultLicense", "rustCrates", "npmPackages"],
    pattern: nodeFormatArguments,
    templates: {
      dependencyNotFound: "%s", dependencyHasNoEntry: "%s%s", missingLicenseName: "%s%s", missingLicenseFile: "%s%s%s",
      license: "%s", source: "%s", download: "%s", authors: "%s", texts: "%s", textNumber: "%s", users: "%s",
      outdated: "%s", summarySection: "%s%s", summary: "%s%s",
    },
  },
  "windows.en.json": {
    text: [
      "cannotReadCargo", "missingVersion", "installerBuildFailed", "installerPathRequired", "unpackFailed",
      "httpsRequired", "invalidMinisign", "cannotReadPackage", "invalidImportantBelow", "updaterSettingsRequired",
      "signedVersionRequired", "signingKeyRequired", "releaseBuildFailed", "signingKeyMismatch", "signatureVersionMismatch",
      "unexpectedInstallerName",
    ],
    pattern: braceArguments,
    templates: { missingInstallerFile: "{0}", installerFileHashMismatch: "{0}", conptyHashMismatch: "{0}" },
  },
};
const syncCatalog = "sync.en.txt";
const toolCatalogDirectory = "tools/i18n/";
const toolCatalogFiles = [...Object.keys(toolJsonCatalogs), syncCatalog].map(name => toolCatalogDirectory + name);

function nonemptyText(value) {
  return typeof value === "string" && value.trim().length > 0;
}

function jsonObject(value) {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function checkToolCatalog(source, file) {
  const name = file.slice(toolCatalogDirectory.length);
  const findings = [];
  function report(code, value, line = 1) {
    findings.push({ code, line, column: 1, value });
  }
  function message(key, value, valid = nonemptyText, line = 1) {
    if (value === undefined) report("language/missing-tool-message", key, line);
    else if (!valid(value)) report("language/invalid-tool-message", key, line);
    else return true;
    return false;
  }
  function template(key, value, pattern, expected, line = 1) {
    if (!message(key, value, nonemptyText, line)) return;
    const actual = (value.match(pattern) ?? []).filter(token => !escapedFormatArguments.has(token)).join("");
    if (actual !== expected) report("language/mismatched-tool-arguments", key, line);
  }

  if (source === undefined) {
    report("language/missing-tool-catalog", name);
    return findings;
  }

  if (name === syncCatalog) {
    // Both shell `read` calls need LF-terminated lines.
    const lines = source.split("\n");
    if (lines.length !== 3 || lines[2] || source.includes("\r")) {
      report("language/invalid-tool-catalog", name);
    } else {
      message("missing_local_app_data", lines[0]);
      template("unmarked_mirror", lines[1], shellFormatArguments, "%s%s", 2);
    }
    return findings;
  }

  let catalog;
  try {
    catalog = JSON.parse(source);
  } catch {
    report("language/invalid-tool-catalog", name);
    return findings;
  }
  if (!jsonObject(catalog)) {
    report("language/invalid-tool-catalog", name);
    return findings;
  }

  const { text, pattern, templates } = toolJsonCatalogs[name];
  for (const key of text) message(key, catalog[key]);
  for (const [key, expected] of Object.entries(templates)) template(key, catalog[key], pattern, expected);
  if (name === "licenses.en.json") {
    message("header", catalog.header, value => Array.isArray(value) &&
      value.every(line => typeof line === "string") && value.some(nonemptyText));
    if (message("copyright", catalog.copyright, jsonObject)) {
      const packages = new Set(["webview2-com", "webview2-com-sys", ...Object.keys(catalog.copyright)]);
      for (const pkg of packages) message(`copyright.${pkg}`, catalog.copyright[pkg]);
    }
  }
  return findings;
}

export function checkLanguage(source, file) {
  const path = file.replaceAll("\\", "/");
  if (toolCatalogFiles.includes(path)) return checkToolCatalog(source, path);

  const findings = [];
  function report(offset, value, humanText, machine = false) {
    if (machine && !humanText && !japaneseLetters.test(value)) return;
    const code = languageKind(value, humanText);
    if (!code) return;
    const preceding = source.slice(0, offset);
    findings.push({
      code,
      line: preceding.split("\n").length,
      column: offset - preceding.lastIndexOf("\n"),
      value: value.replace(/^[ \t\r\n]+|[ \t\r\n]+$/g, "").slice(0, 160),
    });
  }

  // The NSIS catalog is data with a declarative grammar. Refuse executable
  // instructions inside it so they cannot bypass the source checks.
  if (path === installerResourceFile) {
    return installerResource(source).findings;
  }

  switch (extname(file)) {
    case ".svelte":
    case ".html":
      markup(source, file, report);
      break;
    case ".rs":
      rust(source, report);
      break;
    case ".sh":
    case ".bash":
    case ".ps1":
    case ".py":
    case ".nsi":
    case ".nsh":
      script(source, file, report);
      break;
    case ".yml":
    case ".yaml":
      workflow(source, file, report);
      break;
    case ".css":
      css(source, report);
      break;
    default:
      typescript(source, file, report);
  }
  return findings.sort((left, right) => left.line - right.line || left.column - right.column);
}

const sourceFiles = /\.(?:[cm]?[jt]sx?|svelte|html|css|rs|sh|bash|ps1|py|nsi|nsh|ya?ml)$/;
const generated = new Set(["node_modules", "target", "dist"]);
const vendor = new Set(["src-tauri/resources/conpty", "src-tauri/resources/licenses"]);

function* walk(root, relative) {
  for (const entry of readdirSync(join(root, relative), { withFileTypes: true })) {
    if (entry.name.startsWith(".")) continue;
    const file = join(relative, entry.name);
    if (entry.isDirectory()) {
      if (!generated.has(entry.name) && !vendor.has(file.replaceAll("\\", "/"))) yield* walk(root, file);
    } else if (entry.isFile() && sourceFiles.test(entry.name)) {
      yield file;
    }
  }
}

function readOptionalSource(root, file) {
  try {
    return readFileSync(join(root, file), "utf8");
  } catch (error) {
    if (error.code !== "ENOENT") throw error;
    return undefined;
  }
}

function main() {
  const root = process.argv[2] ? resolve(process.argv[2]) : resolve(dirname(modulePath), "..");
  function report(file, { code, line, column, value }) {
    console.error(`${file}:${line}:${column} ${code} ${JSON.stringify(value)}`);
    process.exitCode = 1;
  }
  const installer = readOptionalSource(root, installerFile);
  const resource = readOptionalSource(root, installerResourceFile);
  for (const finding of checkInstallerContract(installer, resource)) {
    report(finding.file, finding);
  }
  for (const file of toolCatalogFiles) {
    for (const finding of checkLanguage(readOptionalSource(root, file), file)) {
      report(file, finding);
    }
  }

  const scopes = ["src", "src-tauri", "tests", "tools", ".github"];
  const entryPoints = readdirSync(root, { withFileTypes: true })
    .filter(entry => entry.isFile() && sourceFiles.test(entry.name))
    .map(entry => entry.name);
  const files = [...entryPoints, ...scopes.flatMap(scope => [...walk(root, scope)])];
  for (const file of files.sort()) {
    if (file.replaceAll("\\", "/") === installerResourceFile) continue;
    const source = readFileSync(join(root, file), "utf8");
    for (const finding of checkLanguage(source, file)) {
      report(file, finding);
    }
  }
}

function invokedDirectly() {
  if (!process.argv[1]) return false;
  try {
    return realpathSync(process.argv[1]) === modulePath;
  } catch {
    return false;
  }
}

if (invokedDirectly()) main();
