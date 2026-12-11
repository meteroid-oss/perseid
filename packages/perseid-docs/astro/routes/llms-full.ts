import type { APIRoute } from "astro";
import { getCollection } from "astro:content";
import config from "virtual:perseid-docs/config";
import { formatHref, guideMarkdown, markdownPages, siteRoutes } from "perseid-docs/routes";

/** llms-full.txt: every guide, then every operation and webhook of each reference with its cURL
 * sample but not its types, in one file for an agent to read whole. A `public/llms-full.txt`
 * takes its place. */
export const GET: APIRoute = async ({ site }) => {
  const origin = site ? site.origin : "";
  const source = (path: string) => `Source: ${origin}${formatHref(path, config.format)}`;
  const index = `${origin}${config.format.base.replace(/\/+$/, "")}/llms.txt`;
  const parts = [
    `# ${config.title}\n\n> Every page in one file. Operations leave out their types and response examples: each page's Markdown, its URL plus \`.md\`, has them, and ${index} lists every page.`,
  ];
  if (config.llms?.intro) parts.push(config.llms.intro.trim());
  const docs = (await getCollection("docs")).sort((a, b) => a.id.localeCompare(b.id));
  for (const e of docs) {
    const text = guideMarkdown(e.data.title, e.data.description, e.body ?? "");
    parts.push(text.replace(/^(# .+)\n/, `$1\n${source(e.id === "index" ? "" : e.id)}\n`).trim());
  }
  for (const r of config.references) {
    for (const page of markdownPages(siteRoutes(r, config.format), { languages: ["curl"], compact: true })) {
      if (page.kind !== "operation" && page.kind !== "webhook") continue;
      parts.push(page.text.replace(/^(# .+)\n/, `$1\n${source(page.path)}\n`).trim());
    }
  }
  return new Response(`${parts.join("\n\n")}\n`, { headers: { "Content-Type": "text/plain; charset=utf-8" } });
};
