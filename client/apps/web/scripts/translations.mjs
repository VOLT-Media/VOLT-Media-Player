// Finds the text in the player and server admin, and compares it with the translations.
// See client/packages/web-foundation/translations/README.md.
import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";

const client = resolve(dirname(fileURLToPath(import.meta.url)), "../../..");
const sources = ["apps/web/src", "apps/server-web/src", "packages/web-ui/src", "packages/web-foundation/src"];
const folder = join(client, "packages/web-foundation/translations");
export const languages = readdirSync(folder).filter(file => file.endsWith(".json")).map(file => file.slice(0, -5));

const read = file => JSON.parse(readFileSync(file, "utf8"));
export const catalogue = language => read(join(folder, `${language}.json`));

function sourceFiles(directory) {
  return readdirSync(directory, { withFileTypes: true }).flatMap(entry => {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) return entry.name === "test" ? [] : sourceFiles(path);
    return /\.tsx?$/.test(entry.name) && !/\.test\.|\.d\.ts$/.test(entry.name) ? [path] : [];
  });
}

/** Every text handed to t, msg, rich or plural in one file, and any use that cannot work. */
export function collect(code, name) {
  const file = ts.createSourceFile(name, code, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const texts = new Map(), problems = [];
  const imported = new Set();
  const report = (node, message) => problems.push(`${name}:${file.getLineAndCharacterOfPosition(node.getStart()).line + 1} ${message}`);
  (function visit(node, inFunction) {
    if (ts.isImportSpecifier(node)) imported.add(node.name.text);
    if (ts.isCallExpression(node) && ts.isIdentifier(node.expression) && imported.has(node.expression.text)) {
      const call = node.expression.text;
      if (["t", "msg", "rich", "plural"].includes(call)) {
        const text = node.arguments[call === "plural" ? 2 : 0];
        if (text && ts.isStringLiteralLike(text)) texts.set(text.text, { plural: call === "plural" || !!texts.get(text.text)?.plural });
        else if (!text || ts.isTemplateExpression(text) || ts.isBinaryExpression(text)) report(node, `${call}() needs its text in one piece. Use {placeholders} instead of joining strings.`);
        if (call !== "msg" && !inFunction) report(node, `${call}() runs here before the language is known. Mark the text with msg(), and call t() where it is shown.`);
      }
    }
    ts.forEachChild(node, child => visit(child, inFunction || ts.isFunctionLike(node)));
  })(file, false);
  return { texts, problems };
}

export function collectAll() {
  const texts = new Map(), problems = [];
  for (const path of sources.flatMap(source => sourceFiles(join(client, source)))) {
    const found = collect(readFileSync(path, "utf8"), relative(client, path));
    problems.push(...found.problems);
    found.texts.forEach((use, text) => texts.set(text, { plural: use.plural || !!texts.get(text)?.plural }));
  }
  return { texts, problems };
}

const placeholders = text => [...new Set(text.match(/\{\w+\}|<\/?\w+>/g) ?? [])].sort().join(" ");

/** What is wrong with one language's translation of a text, or null. */
export function translationProblem(language, text, translation) {
  const forms = typeof translation === "string" ? { other: translation } : translation;
  if (typeof translation !== "string") {
    // Spanish, French and Portuguese use "many" from a million up, and "other" reads well there.
    const needed = new Intl.PluralRules(language).resolvedOptions().pluralCategories.filter(form => form !== "many" || !/^(es|fr|pt|it)/.test(language));
    const absent = needed.filter(form => !forms[form]);
    if (absent.length) return `is missing the plural form ${absent.join(", ")}`;
  }
  for (const [form, words] of Object.entries(forms)) {
    if (!words.trim()) return "is empty";
    // "one film" need not repeat the number.
    const expected = placeholders(text), actual = placeholders(words);
    if (expected !== actual && !(form === "one" && expected.replace("{count}", "").trim() === actual.replace("{count}", "").trim())) {
      return `has ${actual || "no placeholders"}, but the English has ${expected || "none"}`;
    }
  }
  return null;
}

export function compare() {
  const { texts, problems } = collectAll();
  const missing = {}, unused = {};
  for (const language of languages) {
    const entries = catalogue(language);
    missing[language] = [...texts.keys()].filter(text => !Object.hasOwn(entries, text));
    unused[language] = Object.keys(entries).filter(text => !texts.has(text));
    for (const [text, translation] of Object.entries(entries)) {
      const problem = translationProblem(language, text, translation);
      if (problem) problems.push(`${language}.json: the translation of "${text}" ${problem}`);
    }
  }
  return { texts, problems, missing, unused };
}

const write = (language, entries) => writeFileSync(join(folder, `${language}.json`),
  JSON.stringify(Object.fromEntries(Object.entries(entries).sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0)), null, 2) + "\n");

/** Adds { "English text": { "de": "…", "es": "…" } } to each language's file. */
function add(file) {
  const added = Object.entries(read(file));
  for (const language of languages) {
    write(language, { ...catalogue(language), ...Object.fromEntries(added.filter(([, each]) => each[language]).map(([text, each]) => [text, each[language]])) });
  }
}

function tidy() {
  const { unused } = compare();
  for (const language of languages) write(language, Object.fromEntries(Object.entries(catalogue(language)).filter(([text]) => !unused[language].includes(text))));
}

function main([command, file]) {
  if (command === "add" && file && existsSync(file)) add(file);
  else if (command === "tidy") tidy();
  else if (command && command !== "missing") {
    console.error("Use: npm run translations -- [missing | add <file.json> | tidy]");
    process.exit(2);
  }
  const { texts, problems, missing, unused } = compare();
  if (command === "missing") {
    const wanted = [...new Set(Object.values(missing).flat())].sort();
    console.log(JSON.stringify(Object.fromEntries(wanted.map(text => [text, Object.fromEntries(languages.filter(language => missing[language].includes(text))
      .map(language => [language, texts.get(text).plural ? { one: "", other: "" } : ""]))])), null, 2));
    return;
  }
  for (const language of languages) console.log(`${language}: ${texts.size - missing[language].length} of ${texts.size} translated, ${unused[language].length} no longer used`);
  problems.forEach(problem => console.error(problem));
  if (problems.length) process.exit(1);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main(process.argv.slice(2));
