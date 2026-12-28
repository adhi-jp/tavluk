import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { checkInstallerContract, checkLanguage } from "./check-language.mjs";

const fixtures = JSON.parse(readFileSync(new URL("../tests/fixtures/language-source.json", import.meta.url), "utf8"));

for (const { file, id, source, expected, columns } of fixtures) {
  test(id, () => {
    const actual = checkLanguage(source, file);
    assert.deepEqual(actual.map(({ code, line }) => [code, line]), expected);
    if (columns) assert.deepEqual(actual.map(({ column }) => column), columns);
  });
}

const installerFile = "src-tauri/windows/installer.nsh";
const resourceFile = "src-tauri/windows/i18n/strings.nsh";
const installer = readFileSync(new URL("../" + installerFile, import.meta.url), "utf8");
const resource = readFileSync(new URL("../" + resourceFile, import.meta.url), "utf8");

function mutateResource(pattern, replacement, matches = 1) {
  assert.equal([...resource.matchAll(pattern)].length, matches);
  const changed = resource.replace(pattern, replacement);
  assert.notEqual(changed, resource);
  return changed;
}

function checkContract(installerSource, resourceSource) {
  return checkInstallerContract(installerSource, resourceSource).map(({ file, code, value }) => [file, code, value]);
}

test("nsis-production-contract", () => {
  assert.deepEqual(checkContract(installer, resource), []);
});

test("nsis-production-contract-formatting", () => {
  const formattedInstaller = installer.trimStart().replace(/\r?\n/g, "\r\n");
  const formattedResource = resource.trimStart().split(/\r?\n/).map(line =>
    (line.endsWith('"') ? line.slice(0, -1) + ';"' : line) + "; ${TAVLUK_COMMENT_ONLY}",
  ).join("\r\n");
  assert.deepEqual(checkContract(
    "\uFEFF; $(tavlukCommentOnly)\r\n" + formattedInstaller + "\r\nAbort \"$(tavlukReplaceFailed)\" ; ${TAVLUK_COMMENT_ONLY}",
    "\uFEFF" + formattedResource,
  ), []);
});

test("nsis-production-contract-wrong-id", () => {
  const changed = mutateResource(/TAVLUK_LANG_ENGLISH 1033/g, "TAVLUK_LANG_ENGLISH 1040");
  assert.deepEqual(checkContract(installer, changed), [
    [resourceFile, "language/invalid-installer-language-id", "TAVLUK_LANG_ENGLISH=1033"],
  ]);
});

test("nsis-production-contract-swapped-ids", () => {
  const changed = mutateResource(/(TAVLUK_LANG_(?:ENGLISH|JAPANESE)) (1033|1041)/g,
    (_, name, id) => name + " " + (id === "1033" ? "1041" : "1033"), 2);
  assert.deepEqual(checkContract(installer, changed), [
    [resourceFile, "language/invalid-installer-language-id", "TAVLUK_LANG_ENGLISH=1033"],
    [resourceFile, "language/invalid-installer-language-id", "TAVLUK_LANG_JAPANESE=1041"],
  ]);
});

test("nsis-production-contract-swapped-language-constants", () => {
  const changed = mutateResource(/^(LangString tavlukReplaceFailed \$\{TAVLUK_LANG_)(ENGLISH|JAPANESE)\}/gm,
    (_, prefix, locale) => prefix + (locale === "ENGLISH" ? "JAPANESE" : "ENGLISH") + "}", 2);
  assert.deepEqual(checkContract(installer, changed), [
    [resourceFile, "language/wrong-installer-translation-language", "tavlukReplaceFailed:TAVLUK_LANG_JAPANESE"],
    [resourceFile, "language/wrong-installer-translation-language", "tavlukReplaceFailed:TAVLUK_LANG_ENGLISH"],
  ]);
});

test("nsis-production-contract-copied-translation", () => {
  const english = /^LangString tavlukReplaceFailed \$\{TAVLUK_LANG_ENGLISH\} (.+)$/m.exec(resource)[1];
  const changed = mutateResource(/^(LangString tavlukReplaceFailed \$\{TAVLUK_LANG_JAPANESE\} ).+$/gm,
    (_, prefix) => prefix + english);
  assert.deepEqual(checkContract(installer, changed), [
    [resourceFile, "language/wrong-installer-translation-language", "tavlukReplaceFailed:TAVLUK_LANG_JAPANESE"],
  ]);
});

test("nsis-production-contract-duplicate-id", () => {
  const changed = mutateResource(/!define TAVLUK_LANG_ENGLISH 1033/g, "$&\n$&");
  assert.deepEqual(checkContract(installer, changed), [
    [resourceFile, "language/duplicate-installer-language-id", "TAVLUK_LANG_ENGLISH"],
  ]);
});

test("nsis-production-contract-missing-id", () => {
  const changed = mutateResource(/!define TAVLUK_LANG_JAPANESE 1041\r?\n/g, "");
  assert.deepEqual(checkContract(installer, changed), [
    [resourceFile, "language/missing-installer-language-id", "TAVLUK_LANG_JAPANESE"],
  ]);
});

test("nsis-production-contract-missing-translation-pair", () => {
  const changed = mutateResource(/^LangString tavlukReplaceFailed [^\r\n]+\r?\n/gm, "", 2);
  assert.deepEqual(checkContract(installer, changed), [
    [installerFile, "language/missing-installer-translation", "tavlukReplaceFailed"],
  ]);
});

test("nsis-production-contract-missing-definition", () => {
  const changed = mutateResource(/^!define TAVLUK_(?:LANGUAGE_PROMPT|WRONG_LANGUAGE_HOOK) [^\r\n]+\r?\n/gm, "", 2);
  assert.deepEqual(checkContract(installer, changed), [
    [installerFile, "language/missing-installer-definition", "TAVLUK_LANGUAGE_PROMPT"],
    [installerFile, "language/missing-installer-definition", "TAVLUK_WRONG_LANGUAGE_HOOK"],
  ]);
});

test("nsis-production-contract-missing-include", () => {
  const include = /^!include "\$\{__FILEDIR__\}[\\/]i18n[\\/]strings\.nsh"$/gm;
  assert.equal([...installer.matchAll(include)].length, 1);
  const unresolved = '!include "${__FILEDIR__}/i18n/strings.nsh"';
  for (const replacement of ["", "; $&", "# $&", "/*\n$&\n*/", unresolved]) {
    assert.deepEqual(checkContract(installer.replace(include, replacement), resource), [
      [installerFile, "language/missing-installer-resource-include", resourceFile],
    ]);
  }
});

test("nsis-production-contract-reads-hook-references", () => {
  const renamedString = installer.replace("$(tavlukReplaceFailed)", "$(tavlukRenamed)");
  const changed = renamedString.replace("${TAVLUK_LANGUAGE_PROMPT}", "${TAVLUK_RENAMED_PROMPT}");
  assert.notEqual(renamedString, installer);
  assert.notEqual(changed, renamedString);
  assert.deepEqual(checkContract(changed, resource), [
    [installerFile, "language/missing-installer-definition", "TAVLUK_RENAMED_PROMPT"],
    [installerFile, "language/missing-installer-translation", "tavlukRenamed"],
  ]);
});

test("nsis-production-contract-missing-file", () => {
  assert.deepEqual(checkContract(installer, undefined), [
    [resourceFile, "language/missing-installer-file", resourceFile],
  ]);
  assert.deepEqual(checkContract(undefined, resource), [
    [installerFile, "language/missing-installer-file", installerFile],
  ]);
});

const toolCatalogs = Object.fromEntries(["release.en.json", "licenses.en.json", "windows.en.json", "sync.en.txt"]
  .map(name => [name, readFileSync(new URL("./i18n/" + name, import.meta.url), "utf8")]));

function checkToolCatalog(name, source) {
  return checkLanguage(source, "tools/i18n/" + name).map(({ code, value }) => [code, value]);
}

function updateToolCatalog(name, update) {
  const catalog = JSON.parse(toolCatalogs[name]);
  update(catalog);
  return checkToolCatalog(name, JSON.stringify(catalog));
}

test("tools-production-catalogs", () => {
  for (const [name, source] of Object.entries(toolCatalogs)) {
    assert.deepEqual(checkToolCatalog(name, source), []);
  }
});

test("tools-missing-catalogs", () => {
  for (const name of Object.keys(toolCatalogs)) {
    assert.deepEqual(checkToolCatalog(name, undefined), [["language/missing-tool-catalog", name]]);
  }
});

test("tools-invalid-json", () => {
  for (const source of ["{", "[]", "null"]) {
    assert.deepEqual(checkToolCatalog("release.en.json", source), [
      ["language/invalid-tool-catalog", "release.en.json"],
    ]);
  }
});

test("tools-release-required-messages", () => {
  assert.deepEqual(updateToolCatalog("release.en.json", catalog => {
    delete catalog.releaseDownloads;
  }), [["language/missing-tool-message", "releaseDownloads"]]);
  assert.deepEqual(updateToolCatalog("release.en.json", catalog => {
    catalog.releaseDownloads = " \t";
  }), [["language/invalid-tool-message", "releaseDownloads"]]);
});

test("tools-release-format-arguments", () => {
  for (const template of ["{}", "{version}", "{setup", "{{setup}}", "{setup}{extra}"]) {
    assert.deepEqual(updateToolCatalog("release.en.json", catalog => {
      catalog.releaseDownloads = template;
    }), [["language/mismatched-tool-arguments", "releaseDownloads"]]);
  }
  assert.deepEqual(updateToolCatalog("release.en.json", catalog => {
    catalog.releaseDownloads += "{{}}";
  }), []);
});

test("tools-license-message-structures", () => {
  assert.deepEqual(updateToolCatalog("licenses.en.json", catalog => {
    catalog.header = [""];
    delete catalog.copyright["webview2-com-sys"];
  }), [
    ["language/invalid-tool-message", "header"],
    ["language/missing-tool-message", "copyright.webview2-com-sys"],
  ]);
});

test("tools-license-format-arguments", () => {
  for (const template of ["%s", "%s%s%s", "%%s%s", "%s%d"]) {
    assert.deepEqual(updateToolCatalog("licenses.en.json", catalog => {
      catalog.summary = template;
    }), [["language/mismatched-tool-arguments", "summary"]]);
  }
});

test("tools-windows-format-arguments", () => {
  assert.deepEqual(updateToolCatalog("windows.en.json", catalog => {
    delete catalog.unexpectedInstallerName;
  }), [["language/missing-tool-message", "unexpectedInstallerName"]]);
  for (const template of ["{1}", "{{0}}", "{0}}", "%s"]) {
    assert.deepEqual(updateToolCatalog("windows.en.json", catalog => {
      catalog.conptyHashMismatch = template;
    }), [["language/mismatched-tool-arguments", "conptyHashMismatch"]]);
  }
});

test("tools-sync-catalog-lines", () => {
  const source = toolCatalogs["sync.en.txt"];
  assert.deepEqual(checkToolCatalog("sync.en.txt", source.trimEnd()), [
    ["language/invalid-tool-catalog", "sync.en.txt"],
  ]);
  assert.deepEqual(checkToolCatalog("sync.en.txt", source.replace(/^[^\n]+/, "")), [
    ["language/invalid-tool-message", "missing_local_app_data"],
  ]);
  for (const template of ["%s", "%s%s%s", "%%s%s", "%s%b", "%s%s%"]) {
    assert.deepEqual(checkToolCatalog("sync.en.txt", source.replace(/\n[^\n]+\n$/, "\n" + template + "\n")), [
      ["language/mismatched-tool-arguments", "unmarked_mirror"],
    ]);
  }
});
