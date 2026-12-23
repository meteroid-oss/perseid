import { createHighlighterCore } from "shiki/core";
import { createJavaScriptRegexEngine } from "shiki/engine/javascript";
import type { Highlighter } from "./reference/index.js";

const ALIASES: Record<string, string> = { ts: "typescript", bash: "shellscript", sh: "shellscript" };

/** Shiki with a light and a dark theme on every token, which the stylesheet switches. Themes
 * and grammars are imported by name, so a bundler keeps them. */
export async function shikiHighlighter(): Promise<Highlighter> {
  const shiki = await createHighlighterCore({
    // VS Code's Dark+ and Light+: the colors most readers know their code in.
    themes: [import("shiki/dist/themes/light-plus.mjs"), import("shiki/dist/themes/dark-plus.mjs")],
    langs: [
      import("shiki/dist/langs/typescript.mjs"),
      import("shiki/dist/langs/python.mjs"),
      import("shiki/dist/langs/go.mjs"),
      import("shiki/dist/langs/java.mjs"),
      import("shiki/dist/langs/csharp.mjs"),
      import("shiki/dist/langs/fsharp.mjs"),
      import("shiki/dist/langs/rust.mjs"),
      import("shiki/dist/langs/shellscript.mjs"),
      import("shiki/dist/langs/json.mjs"),
    ],
    engine: createJavaScriptRegexEngine(),
  });
  const loaded = new Set(shiki.getLoadedLanguages());
  const themes = { light: "light-plus", dark: "dark-plus" };
  return (code, grammar) => {
    const name = ALIASES[grammar] ?? grammar;
    const lang = loaded.has(name) ? name : "text";
    const html = shiki.codeToHtml(code, { lang, themes, defaultColor: false });
    return html.replace(/^<pre[^>]*><code>/, "").replace(/<\/code><\/pre>$/, "");
  };
}
