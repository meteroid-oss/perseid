import type { APIRoute } from "astro";
import { getCollection } from "astro:content";
import config from "virtual:perseid-docs/config";
import { markdownHref, markdownPages, siteRoutes } from "perseid-docs/routes";

/** llms.txt: the site's intro, then every page with its Markdown URL and description, the
 * convention agents look for. A `public/llms.txt` of the site takes its place. */
export const GET: APIRoute = async ({ site }) => {
  const origin = site ? site.origin : "";
  const docs = (await getCollection("docs")).sort((a, b) => a.id.localeCompare(b.id));
  const lines = [`# ${config.title}`, "", ...(config.description ? [`> ${config.description}`, ""] : [])];
  if (config.llms?.intro) lines.push(config.llms.intro.trim(), "");
  lines.push(`The whole documentation in one file: ${origin}${config.format.base.replace(/\/+$/, "")}/llms-full.txt`, "", "## Docs", "");
  for (const e of docs) {
    lines.push(`- [${e.data.title}](${origin}${markdownHref(e.id, config.format)})${e.data.description ? `: ${e.data.description}` : ""}`);
  }
  for (const r of config.references) {
    lines.push("", `## ${r.label}`, "");
    for (const page of markdownPages(siteRoutes(r, config.format))) {
      lines.push(`- [${page.title}](${origin}${markdownHref(page.path, config.format)})${page.description ? `: ${page.description}` : ""}`);
    }
  }
  return new Response(`${lines.join("\n")}\n`, { headers: { "Content-Type": "text/plain; charset=utf-8" } });
};
