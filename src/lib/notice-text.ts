function lineText(line: string) {
  // Hide code before processing links, emphasis and table cells.
  const code: string[] = [];
  let text = line.trim().replaceAll("\0", " ")
    .replace(/(?<!`)(`+)(?!`)(.+?)(?<!`)\1(?!`)/g, (_, _marks, value: string) => {
      code.push(value);
      return "\0" + (code.length - 1) + "\0";
    })
    .replace(/^(?:>\s*)+/, "")
    .replace(/^#{1,6}\s+/, "");
  if (/^([-*_])(?:\s*\1){2,}$/.test(text)) return "";
  text = text.replace(/^[-*+]\s+/, "・");
  if (text.startsWith("|") && text.endsWith("|")) {
    const cells = text.slice(1, -1).split("|").map(cell => cell.trim());
    if (cells.every(cell => /^:?-+:?$/.test(cell))) return "";
    text = cells.join(" / ");
  }
  return text.replace(/(?<!\w)\[([^\[\]]+)\]\((?:[^()]|\([^()]*\))*\)/g, "$1")
    // Between two letters, digits or slashes the sign is an operator or a path.
    .replace(/(?:(?<![a-z0-9/])\*\*|\*\*(?![a-z0-9/]))(?=\S)((?:(?!\*\*).)+?)(?<!\s)(?:\*\*(?![a-z0-9/])|(?<![a-z0-9/])\*\*)/gi, "$1")
    .replace(/\0(\d+)\0/g, (_, i: string) => code[Number(i)]!);
}

export function tidy(answer: string) {
  const lines: string[] = [];
  let fence = "";
  for (const line of answer.split(/\r\n?|\n/)) {
    if (fence) {
      const end = line.trim();
      if (end.startsWith(fence) && /^(?:`+|~+)$/.test(end)) fence = "";
      else lines.push(line);
      continue;
    }
    const start = /^\s*(`{3,}(?=[^`]*$)|~{3,})/.exec(line);
    if (start) {
      fence = start[1]!;
      continue;
    }
    const text = lineText(line);
    if (text) lines.push(text);
  }
  const text = lines.join("\n");
  if (/^[\s\p{P}<>`~|+=]*$/u.test(text)) return "";
  const chars = Array.from(text);
  return chars.length > 1000 ? chars.slice(0, 999).join("") + "…" : text;
}

export function blocked(text: string, fromMessage: boolean) {
  const prefix = fromMessage ? /^Approval requested: / : /^(?:answer: |approve )/;
  const rest = text.replace(prefix, "");
  return rest.trim() ? rest : text;
}

export function untitled(text: string) {
  const rest = text.replace(/^Question: /, "");
  return rest !== text && rest.trim() ? { label: "質問", text: rest } : { label: "", text };
}
