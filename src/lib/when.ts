import type { Locale } from "./language";

export function when(time: number, locale: Locale) {
  const date = new Date(time);
  const clock = date.toLocaleTimeString(locale, { hour: "2-digit", minute: "2-digit", hourCycle: "h23" });
  if (date.toDateString() === new Date().toDateString()) return clock;
  return date.toLocaleDateString(locale, { month: "numeric", day: "numeric" }) + " " + clock;
}
