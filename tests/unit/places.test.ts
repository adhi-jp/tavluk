import { expect, test } from "vitest";
import { candidates, filter, isPath, type Place } from "../../src/lib/places";
import fixture from "../fixtures/places.json";

test.each(["~", "~/dev", "~\\dev", "/", "/home/me", "C:\\work", "c:/work", "\\\\server\\share"])("%s is a path", text => {
  expect(isPath(text)).toBe(true);
});

test.each(["", "app", "~app", "C:", "C:work", "dev/app", "\\work", " "])("%j is no path", text => {
  expect(isPath(text)).toBe(false);
});

const place = (shell: Place["shell"], directory: string, reported?: boolean): Place =>
  ({ shell, directory, ...(reported && { reported }) });

test("candidates keep their order and origin and appear once in each environment", () => {
  const first = place("pwsh", "C:\\Work\\App", true);
  const linux = place("wsl:Ubuntu", "/home/me/App");
  const list = [
    first, place("wsl:Ubuntu", "~"), linux,
    place("powershell", "c:/work/app/"), place("wsl:ubuntu", "/home/me/App"),
    place("wsl:Ubuntu", "/home/me/app"), place("wsl:Debian", "/home/me/App"), place("wsl", "/home/me/App"),
  ];
  const result = candidates(list);
  expect(result).toEqual([first, linux, list[5], list[6], list[7]]);
  expect(result[0]).toBe(first);
  expect(candidates(list, "wsl:Ubuntu")).toEqual([first, linux, list[5], list[6]]);
  expect(candidates([list[7]!, linux], "wsl:Ubuntu")).toEqual([list[7]]);
});

test("the filter ignores case, the kind of slash and a leading ~", () => {
  const app = place("wsl", "/home/me/dev/App");
  const site = place("pwsh", "C:\\dev\\site");
  const list = [app, site];
  expect(filter(list, "")).toEqual(list);
  expect(filter(list, "DEV")).toEqual(list);
  expect(filter(list, "app")).toEqual([app]);
  expect(filter(list, "~/dev/app")).toEqual([app]);
  expect(filter(list, "~app")).toEqual([app]);
  expect(filter(list, "dev/site")).toEqual([site]);
  expect(filter(list, "me\\dev")).toEqual([app]);
  expect(filter(list, fixture.candidates.unmatchedQuery)).toEqual([]);
});
