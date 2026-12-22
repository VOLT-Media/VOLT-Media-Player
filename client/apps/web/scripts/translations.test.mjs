import { describe, expect, it } from "vitest";
import { LANGUAGES } from "@volt/web-foundation";
import { collect, compare, languages, translationProblem } from "./translations.mjs";

const header = 'import { msg, plural, t } from "@volt/web-foundation";\n';

describe("translations", () => {
  it("have no mistakes in the code or in any language's file", () => {
    expect(compare().problems).toEqual([]);
  });

  it("cover every language people can pick", () => {
    expect(["en", ...languages].sort()).toEqual(LANGUAGES.map(({ code }) => code).sort());
  });

  it("finds text, and use of it that cannot be translated", () => {
    const found = collect(`${header}const early = t("Too early"); const later = msg("Later");
      function Page() { return [t("Whole"), plural(2, "{count} film", "{count} films"), t(\`Hello \${name}\`), t("a" + name)]; }`, "page.tsx");
    expect([...found.texts.keys()]).toEqual(["Too early", "Later", "Whole", "{count} films"]);
    expect(found.problems.map(problem => problem.split(" ")[0])).toEqual(["page.tsx:2", "page.tsx:3", "page.tsx:3"]);
  });

  it("ignores other functions called t", () => {
    expect(collect("const t = (value) => value; t(`a${1}`);", "other.ts")).toEqual({ texts: new Map(), problems: [] });
  });

  it("notices a lost placeholder and a missing plural form", () => {
    expect(translationProblem("de", "Remove {name}?", "Entfernen?")).toMatch("no placeholders");
    expect(translationProblem("de", "Open <link>this</link>", "<link>Das</link> öffnen")).toBeNull();
    expect(translationProblem("de", "{count} films", { other: "{count} Filme" })).toMatch("one");
    expect(translationProblem("es", "{count} films", { one: "una película", other: "{count} películas" })).toBeNull();
  });
});
