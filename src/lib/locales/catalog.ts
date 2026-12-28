export type Labels = { [key: string]: Labels | string };
export type Catalog = Record<string, { labels: Labels; templates: Record<string, string> }>;
export type TemplateArguments = Record<string, readonly string[]>;

const tokens = /{{|}}|{([a-zA-Z_][a-zA-Z0-9_]*)}|[{}]/g;

function fail(code: string, path: string): never {
  throw new Error(code + ": " + path);
}

function visitTokens(
  text: string, path: string, argument: (name: string) => string,
): string {
  return text.replace(tokens, (token: string, name?: string) => {
    if (name !== undefined) return argument(name);
    if (token.length === 2) return token[0]!;
    return fail("catalog/invalid-brace", path);
  });
}

function validateText(text: unknown, path: string, expected: readonly string[]) {
  if (typeof text !== "string" || !text.trim()) fail("catalog/invalid-text", path);
  const actual = new Set<string>();
  visitTokens(text, path, name => {
    actual.add(name);
    return "";
  });
  for (const name of expected) if (!actual.has(name)) fail("catalog/missing-argument", path + "." + name);
  for (const name of actual) if (!expected.includes(name)) fail("catalog/extra-argument", path + "." + name);
}

function checkKeys(value: unknown, expected: readonly string[], path: string): asserts value is Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value)) fail("catalog/invalid-section", path);
  for (const key of expected) if (!Object.hasOwn(value, key)) fail("catalog/missing-key", path + "." + key);
  for (const key of Object.keys(value)) if (!expected.includes(key)) fail("catalog/extra-key", path + "." + key);
}

function validateLabels(value: unknown, reference: Labels, path: string) {
  checkKeys(value, Object.keys(reference), path);
  for (const [key, label] of Object.entries(reference)) {
    const target = path + "." + key;
    if (typeof label === "string") validateText(value[key], target, []);
    else validateLabels(value[key], label, target);
  }
}

export function validateCatalogs(
  reference: Catalog, catalogs: Record<string, unknown>, argumentsByFeature: Record<string, TemplateArguments>,
) {
  for (const feature of Object.keys(argumentsByFeature)) {
    if (!Object.hasOwn(reference, feature)) fail("catalog/missing-key", feature);
  }
  for (const [locale, catalog] of Object.entries(catalogs)) {
    checkKeys(catalog, Object.keys(reference), locale);
    const topLevelLabels = new Set<string>();
    for (const [feature, section] of Object.entries(reference)) {
      const path = locale + "." + feature;
      const source = catalog[feature];
      checkKeys(source, ["labels", "templates"], path);
      validateLabels(source.labels, section.labels, path + ".labels");
      for (const key of Object.keys(section.labels)) {
        if (topLevelLabels.has(key)) fail("catalog/duplicate-label", path + ".labels." + key);
        topLevelLabels.add(key);
      }

      const expected = argumentsByFeature[feature] ?? {};
      const templates = source.templates;
      checkKeys(templates, Object.keys(expected), path + ".templates");
      for (const [key, names] of Object.entries(expected)) {
        validateText(templates[key], path + ".templates." + key, names);
      }
    }
  }
}

type LabelValues<T extends Labels> = {
  [K in keyof T]: T[K] extends Labels ? LabelValues<T[K]> : string;
};

export function readLabels<T extends Labels>(labels: T): LabelValues<T> {
  return Object.fromEntries(Object.entries(labels).map(([key, value]) => [
    key, typeof value === "string" ? visitTokens(value, key, name => fail("catalog/extra-argument", name))
      : readLabels(value),
  ])) as LabelValues<T>;
}

type FormatValues = Record<string, string | number>;

export function formatTemplates<A extends TemplateArguments>(templates: Record<keyof A, string>) {
  return <K extends keyof A>(key: K, ...params: A[K][number] extends never ? [] : [Record<A[K][number], string | number>]) => {
    const values: FormatValues = params[0] ?? {};
    return visitTokens(templates[key], String(key), name => {
      if (!Object.hasOwn(values, name)) return fail("catalog/missing-argument", String(key) + "." + name);
      return String(values[name]);
    });
  };
}
