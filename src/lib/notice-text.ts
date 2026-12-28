import { messages, type Locale } from "./language";
import prefixes from "./notice-prefixes.json";

export const noticeLimit = 200;

// The first part keeps a long run of spaces from being tried again from each of them.
const tags = /(?<!\s)\s*(?:<(?:br\s*\/?|\/?(?:details|summary)(?:\s[^<>]*)?)>\s*)+/gi;

function lineText(line: string, bullet: string) {
  // Hide code before processing links, emphasis and table cells.
  const code: string[] = [];
  let text = line.trim().replaceAll("\0", " ")
    .replace(/(?<!`)(`+)(?!`)(.+?)(?<!`)\1(?!`)/g, (_, _marks, value: string) => {
      code.push(value);
      return "\0" + (code.length - 1) + "\0";
    })
    .replace(/^(?:>\s*)+/, "");
  // A table row stays on one line, and a list sign beside its text.
  text = text.replace(tags, text.includes("|") ? " " : "\n").trim()
    .replace(/^([-*+]|\d+[.)])\n/, "$1 ")
    .replace(/^#{1,6}\s+/gm, "");
  if (/^([-*_])(?:\s*\1){2,}$/.test(text)) return "";
  if (/^[-*+]$/.test(text)) return null;
  text = text.replace(/^[-*+](?:\s+|$)/gm, bullet);
  if (text.startsWith("|") && text.endsWith("|")) {
    const cells = text.slice(1, -1).split("|").map(cell => cell.trim());
    if (cells.every(cell => /^:?-+:?$/.test(cell))) return "";
    text = cells.join(" / ");
  }
  return text.replace(/(?<!\w)!?\[([^\[\]]+)\]\((?:[^()]|\([^()]*\))*\)/g, "$1")
    // Between two letters, digits or slashes the sign is an operator or a path.
    .replace(/(?:(?<![a-z0-9/])\*\*|\*\*(?![a-z0-9/]))(?=\S)((?:(?!\*\*).)+?)(?<!\s)(?:\*\*(?![a-z0-9/])|(?<![a-z0-9/])\*\*)/gis, "$1")
    .replace(/\0(\d+)\0/g, (_, i: string) => code[Number(i)]!);
}

export function tidy(answer: string, locale: Locale) {
  const bullet = messages[locale].listBullet;
  const lines: string[] = [];
  let pendingBullet = false;
  let fence = "";
  let quote = /^/;
  for (const line of answer.split(/\r\n?|\n/)) {
    // The end of a quote also ends a code block in it.
    if (!quote.test(line)) fence = "";
    if (fence) {
      const body = line.replace(quote, "");
      const end = body.trim();
      if (end.startsWith(fence) && /^(?:`+|~+)$/.test(end)) fence = "";
      else lines.push(body);
      continue;
    }
    const start = /^\s*((?:>\s*)*)(`{3,}(?=[^`]*$)|~{3,})/.exec(line);
    if (start) {
      // More quote signs than before the fence belong to the code.
      const depth = start[1]!.split(">").length - 1;
      // Only one part may match a space: a choice at each sign doubles the time to fail.
      quote = depth ? new RegExp(`^(?:\\s*>){${depth}} ?`) : /^/;
      pendingBullet = false;
      fence = start[2]!;
      continue;
    }
    const text = lineText(line, bullet);
    // The text of a list item can begin after a line that held only a tag.
    if (text === null) pendingBullet = true;
    else if (text) {
      lines.push(pendingBullet && !text.startsWith(bullet) ? bullet + text : text);
      pendingBullet = false;
    }
  }
  const text = lines.join("\n");
  if (/^[\s\p{P}<>`~|+=]*$/u.test(text)) return "";
  const chars = Array.from(text);
  return chars.length > 1000 ? chars.slice(0, 999).join("") + "…" : text;
}

export function blocked(text: string, fromMessage: boolean) {
  const candidates = fromMessage ? [prefixes.approval] : prefixes.blocked;
  const prefix = candidates.find(value => text.startsWith(value));
  if (!prefix) return text;
  const rest = text.slice(prefix.length);
  return rest.trim() ? rest : text;
}

// These are display hints from untrusted text. They grant no reply capability.
export function isPrompt(text: string) {
  return text.startsWith(prefixes.question) || text.startsWith(prefixes.approval)
    || prefixes.otherPrompts.some(prefix => text.startsWith(prefix));
}

export function untitled(text: string) {
  if (!text.startsWith(prefixes.question)) return { text };
  const rest = text.slice(prefixes.question.length);
  return rest.trim() ? { heading: "question" as const, text: rest } : { text };
}

// A window activation alone is not evidence that the user saw the question.
export function isQuestion(notice: { heading?: string; status?: string; kind?: string }) {
  return notice.heading === "question" || (notice.status === "blocked" && notice.kind === "question");
}
