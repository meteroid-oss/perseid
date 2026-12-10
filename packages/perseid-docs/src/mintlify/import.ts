import { copyFile, mkdir, readFile, readdir, stat, writeFile } from "node:fs/promises";
import { dirname, extname, join, relative, sep } from "node:path";
import { parse as parseYaml, stringify as stringifyYaml } from "yaml";
import { createRequire } from "node:module";
import { parseSpec } from "../build/spec.js";

const VERSION = (createRequire(import.meta.url)("../../package.json") as { version: string }).version;

/** Mintlify's components that `perseid-docs/mintlify` provides. */
const COMPONENTS = [
  "Accordion", "AccordionGroup", "Card", "CardGroup", "Check", "CodeGroup", "Columns", "Danger",
  "Expandable", "Frame", "Icon", "Info", "Note", "ParamField", "ResponseField", "Step", "Steps",
  "Tab", "Tabs", "Tip", "Update", "Warning",
];

const STATIC = new Set([".png", ".jpg", ".jpeg", ".gif", ".svg", ".webp", ".avif", ".ico", ".mp4", ".webm", ".pdf", ".json", ".txt", ".woff", ".woff2"]);

interface MintNavGroup {
  group: string;
  pages: (string | MintNavGroup)[];
  icon?: string;
}

/** An OpenAPI tab's spec: a path or URL, several, or one with the folder of its pages. */
type MintOpenApi = string | string[] | { source: string; directory?: string };

interface MintTab {
  tab: string;
  groups?: MintNavGroup[];
  pages?: (string | MintNavGroup)[];
  openapi?: MintOpenApi;
  icon?: string;
}

interface MintRedirect {
  source: string;
  destination: string;
  permanent?: boolean;
}

interface MintLink {
  label?: string;
  anchor?: string;
  href: string;
  icon?: string;
}

interface MintConfig {
  navbar?: { links?: MintLink[]; primary?: { type?: string; label?: string; href: string } };
  contextual?: { options?: string[] };
  name?: string;
  colors?: { primary?: string };
  logo?: string | { light?: string; dark?: string; href?: string };
  favicon?: string;
  navigation?: { tabs?: MintTab[]; groups?: MintNavGroup[]; pages?: string[]; global?: { anchors?: MintLink[] } };
  footer?: { socials?: Record<string, string> };
  appearance?: { default?: string };
  redirects?: MintRedirect[];
}

export interface ImportResult {
  pages: number;
  assets: number;
  /** The OpenAPI document the API reference tab named, copied to `api/openapi.json`. */
  openapi?: string;
  /** Whether a snippet is a React component, rendered at build time by `@astrojs/react`. */
  jsx?: boolean;
  /** The specs of the other OpenAPI tabs, copied to `api-<id>/openapi.json`. */
  references: { id: string; openapi: string }[];
  warnings: string[];
}

/** Writes an Astro project rendering the Mintlify docs in `from` with perseid-docs. */
export async function importMintlify(from: string, to: string, site?: string): Promise<ImportResult> {
  const config = JSON.parse(await readFile(join(from, "docs.json"), "utf8")) as MintConfig;
  const warnings: string[] = [];
  const files = await walk(from);
  const result: ImportResult = { pages: 0, assets: 0, references: [], warnings };
  const nav = config.navigation ?? {};
  const tabs: MintTab[] = nav.tabs ?? [{ tab: "Docs", groups: nav.groups ?? [], pages: nav.pages ?? [] }];
  const allPages = tabs.flatMap((t) => [...(t.groups ?? []).flatMap(pagesOf), ...(t.pages ?? []).flatMap(pagesOf)]);
  const home = allPages.includes("index") ? "index" : allPages[0];

  for (const file of files) {
    const rel = relative(from, file);
    if (rel.startsWith(".") || rel.startsWith("node_modules")) continue;
    const ext = extname(rel).toLowerCase();
    if (ext === ".mdx" || ext === ".md") {
      if (rel.startsWith("_snippets") || rel.startsWith("snippets") || /^(readme|contributing|changelog|license)\.mdx?$/i.test(rel)) continue;
      const slug = rel.slice(0, -ext.length);
      const target = slug === home ? "index" : slug;
      const converted = convertPage(await readFile(file, "utf8"), warnings, rel);
      await writeOut(join(to, "src/content/docs", `${target}.mdx`), converted);
      result.pages++;
    } else if (rel.startsWith(`snippets${sep}`)) {
      // Pages import them as `/snippets/...`, from the project's root.
      await mkdir(dirname(join(to, rel)), { recursive: true });
      await copyFile(file, join(to, rel));
      if (/\.[jt]sx$/.test(rel)) result.jsx = true;
    } else if (STATIC.has(ext) && rel !== "docs.json") {
      await mkdir(dirname(join(to, "public", rel)), { recursive: true });
      await copyFile(file, join(to, "public", rel));
      result.assets++;
    }
  }

  const link = (page: string) => (page === home ? "/" : `/${page}`);
  const sidebarOf = (items: (string | MintNavGroup)[]): object[] =>
    items.map((item) =>
      typeof item === "string"
        ? { slug: item === home ? "index" : item }
        : { label: item.group, items: sidebarOf(item.pages) },
    );
  // The first OpenAPI tab is the main reference; the others, such as a legacy version, put their
  // operations in its folder, as Mintlify files every tab's under `api-reference`.
  const references: string[] = [];
  let referenceBase = "api-reference";
  const topics = tabs.map((t, i) => {
    const spec = openapiOf(t.openapi);
    let items: string;
    let first: string | undefined;
    if (spec) {
      if (!result.openapi) {
        result.openapi = spec.source;
        referenceBase = spec.directory ?? referenceBase;
        items = '"reference"';
        first = `/${referenceBase}`;
      } else {
        const id = referenceId(t.tab, i, result.references.map((r) => r.id));
        result.references.push({ id, openapi: spec.source });
        const legacy = /legacy|deprecated/i.test(t.tab);
        references.push(
          `{ id: ${JSON.stringify(id)}, label: ${JSON.stringify(t.tab)}, api: ${JSON.stringify(`api-${id}`)}, operationsBase: ${JSON.stringify(spec.directory ?? referenceBase)}${legacy ? ", legacy: true" : ""} }`,
        );
        items = JSON.stringify(`reference:${id}`);
        first = `/${referenceBase}/${id}`;
      }
    } else {
      items = JSON.stringify(sidebarOf([...(t.groups ?? []), ...(t.pages ?? [])]), null, 2).replace(/\n/g, "\n      ");
      const page = (t.groups ?? []).flatMap(pagesOf)[0] ?? (t.pages ?? []).flatMap(pagesOf)[0];
      first = link(page ?? home ?? "index");
    }
    return `    {\n      label: ${JSON.stringify(t.tab)},\n      link: ${JSON.stringify(first)},\n      items: ${items},\n    }`;
  });
  const redirects: Record<string, string> = {};
  if (home && home !== "index") redirects[`/${home}`] = "/";
  for (const r of config.redirects ?? []) {
    if (/[*:]/.test(r.source)) {
      warnings.push(`redirect ${r.source}: patterns have no static equivalent, dropped`);
      continue;
    }
    redirects[r.source.replace(/\/+$/, "") || "/"] = r.destination === `/${home}` ? "/" : r.destination;
  }

  const logo = typeof config.logo === "string" ? { light: config.logo, dark: config.logo } : config.logo;
  if (logo?.light || logo?.dark) {
    for (const path of [logo.light, logo.dark]) {
      if (path) await copyIfExists(join(from, path), join(to, "src/assets", path));
    }
  }
  const social = Object.entries(config.footer?.socials ?? {}).map(([icon, href]) => ({ icon, label: capitalize(icon), href }));
  const astroConfig = `// @ts-check
import { defineConfig } from "astro/config";${result.jsx ? `\nimport react from "@astrojs/react";` : ""}
import perseidDocs from "perseid-docs";

export default defineConfig({${site ? `\n  site: ${JSON.stringify(site)},` : ""}
  // Mintlify's URLs: no trailing slash, and its redirects.
  trailingSlash: "never",${Object.keys(redirects).length ? `\n  redirects: ${JSON.stringify(redirects, null, 4).replace(/\n}$/, "\n  }")},` : ""}
  integrations: [${result.jsx ? "\n    // The snippets are React components, rendered at build time: no JavaScript reaches the reader.\n    react()," : ""}
    perseidDocs({
      title: ${JSON.stringify(config.name ?? "Docs")},${logo?.light || logo?.dark ? `\n      logo: { light: ${JSON.stringify(`./src/assets/${(logo.light ?? logo.dark)!.replace(/^\//, "")}`)}, dark: ${JSON.stringify(`./src/assets/${(logo.dark ?? logo.light)!.replace(/^\//, "")}`)}, replacesTitle: true },` : ""}${config.favicon ? `\n      favicon: ${JSON.stringify(config.favicon)},` : ""}${social.length ? `\n      social: ${JSON.stringify(social)},` : ""}
${extras(config)}${referenceBase !== "api-reference" ? `      referenceBase: ${JSON.stringify(referenceBase)},\n` : ""}${references.length ? `      references: [\n        ${references.join(",\n        ")},\n      ],\n` : ""}      topics: [
${topics.join(",\n")},
      ],
    }),
  ],
});
`;
  await writeOut(join(to, "astro.config.mjs"), astroConfig);
  await writeOut(
    join(to, "src/content.config.ts"),
    `import { defineCollection } from "astro:content";
import { docsLoader, docsSchema } from "perseid-docs/content";

export const collections = {
  docs: defineCollection({ loader: docsLoader(), schema: docsSchema() }),
};
`,
  );
  await writeOut(
    join(to, "package.json"),
    `${JSON.stringify(
      {
        name: `${(config.name ?? "docs").toLowerCase().replace(/[^a-z0-9]+/g, "-")}`,
        private: true,
        type: "module",
        scripts: {
          dev: "astro dev",
          build: "astro build",
          preview: "astro preview",
        },
        dependencies: {
          astro: "^7.3.6",
          "perseid-docs": `^${VERSION}`,
          ...(result.jsx ? { "@astrojs/react": "^7.1.9", react: "^19.0.0", "react-dom": "^19.0.0" } : {}),
        },
      },
      null,
      2,
    )}\n`,
  );
  if (result.openapi) await copySpec(from, result.openapi, join(to, "api/openapi.json"), warnings);
  for (const r of result.references) await copySpec(from, r.openapi, join(to, `api-${r.id}`, "openapi.json"), warnings);
  if (result.jsx) warnings.push("snippets/: React components, styled for Mintlify's Tailwind: give their classes styles of the site's");
  return result;
}

function openapiOf(openapi: MintOpenApi | undefined): { source: string; directory?: string } | undefined {
  if (!openapi) return undefined;
  if (typeof openapi === "string") return { source: openapi };
  if (Array.isArray(openapi)) return openapi[0] ? { source: openapi[0] } : undefined;
  return { source: openapi.source, ...(openapi.directory ? { directory: openapi.directory.replace(/^\/+|\/+$/g, "") } : {}) };
}

/** `v1` for a tab named "API v1 (legacy)", else the tab's name in lowercase and dashes. */
function referenceId(tab: string, index: number, taken: string[]): string {
  const base = /\bv(\d+)\b/i.exec(tab)?.[0].toLowerCase() ?? (tab.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || `api-${index}`);
  let id = base;
  for (let i = 2; taken.includes(id); i++) id = `${base}-${i}`;
  return id;
}

/** The spec the reference tab names, as `api/openapi.json`: the reference shows cURL until the
 * orchestrator adds `api/docs-data.json`. */
async function copySpec(from: string, location: string, to: string, warnings: string[]) {
  try {
    const text = /^https?:\/\//.test(location)
      ? await (await fetch(location)).text()
      : await readFile(join(from, location), "utf8");
    await writeOut(to, `${JSON.stringify(parseSpec(text, location), null, 2)}\n`);
  } catch (e) {
    warnings.push(`${location}: not copied to api/openapi.json (${(e as Error).message})`);
  }
}

/** The header links, sidebar anchors, page menu and default theme of a Mintlify config. */
function extras(config: MintConfig): string {
  const out: string[] = [];
  const links = (config.navbar?.links ?? []).filter((l) => l.href).map((l) => ({ label: l.label ?? l.anchor ?? l.href, href: l.href }));
  const primary = config.navbar?.primary?.href
    ? { label: config.navbar.primary.label ?? "Get started", href: config.navbar.primary.href }
    : undefined;
  if (links.length || primary) out.push(`navbar: ${JSON.stringify({ ...(links.length ? { links } : {}), ...(primary ? { primary } : {}) })},`);
  const anchors = (config.navigation?.global?.anchors ?? []).map((a) => ({
    label: a.anchor ?? a.label ?? a.href,
    href: a.href,
    ...(a.icon ? { icon: a.icon } : {}),
  }));
  if (anchors.length) out.push(`anchors: ${JSON.stringify(anchors)},`);
  const contextual = (config.contextual?.options ?? []).filter((o) => ["copy", "view", "chatgpt", "claude", "perplexity", "grok"].includes(o));
  if (contextual.length) out.push(`contextual: ${JSON.stringify(contextual)},`);
  if (config.appearance?.default === "dark" || config.appearance?.default === "light") {
    out.push(`appearance: ${JSON.stringify(config.appearance.default)},`);
  }
  return out.map((line) => `      ${line}\n`).join("");
}

/** Mintlify pages often write a callout as a paragraph opening on 💡 **Note**: an Aside. */
export function callouts(body: string): { body: string; used: boolean } {
  let used = false;
  const out = body.replace(/^💡\s*\*\*(Note|Tip|Warning|Important)\s*:?\*\*\s*:?\s*(.+)$/gm, (_, kind: string, text: string) => {
    used = true;
    const tag = kind === "Warning" || kind === "Important" ? "Warning" : kind === "Tip" ? "Tip" : "Note";
    return `<${tag}>\n${text.trim()}\n</${tag}>`;
  });
  return { body: out, used };
}

/** Frontmatter as Starlight reads it, and an import of the Mintlify components the page uses. */
export function convertPage(source: string, warnings: string[], file = "page"): string {
  const match = /^---\r?\n([\s\S]*?)\r?\n---\r?\n?/.exec(source);
  const parsed: unknown = match ? parseYaml(match[1]!) : {};
  const front = (typeof parsed === "string" ? { title: parsed } : parsed ?? {}) as Record<string, unknown>;
  const original = match ? source.slice(match[0].length) : source;
  const out: Record<string, unknown> = { title: front.title ?? titleFrom(original) ?? file };
  if (front.description) out.description = front.description;
  if (front.sidebarTitle) out.sidebar = { label: front.sidebarTitle };
  // "custom" is a blank page; "frame" keeps the sidebar around the page's own layout.
  if (front.mode === "custom") {
    out.template = "splash";
    out.pagefind = true;
  }
  if (front.mode === "wide" || front.mode === "frame") out.tableOfContents = false;
  for (const key of Object.keys(front)) {
    if (!["title", "description", "sidebarTitle", "mode", "icon", "iconType", "og:title", "og:description", "ContentWidth"].includes(key)) {
      warnings.push(`${file}: frontmatter \`${key}\` has no equivalent, dropped`);
    }
  }
  const body = callouts(original).body;
  const plain = stripCode(body);
  const used = COMPONENTS.filter((name) => new RegExp(`<${name}[\\s>/]`).test(plain));
  const imports = used.length ? `import { ${used.join(", ")} } from "perseid-docs/mintlify";\n\n` : "";
  const content = body.replace(/^\s+/, "");
  const framed = front.mode === "frame" || front.mode === "custom" ? `<div class="pd-frame-page" />\n\n${content}` : content;
  return `---\n${stringifyYaml(out).trimEnd()}\n---\n\n${imports}${framed}`;
}

function titleFrom(body: string): string | undefined {
  return /^#\s+(.+)$/m.exec(body)?.[1]?.trim();
}

/** The text outside fenced and inline code. */
function stripCode(text: string): string {
  return text
    .split(/^```[\s\S]*?^```/m)
    .map((t) => t.replace(/`[^`\n]*`/g, ""))
    .join("");
}

function pagesOf(item: string | MintNavGroup): string[] {
  return typeof item === "string" ? [item] : item.pages.flatMap(pagesOf);
}

async function walk(dir: string): Promise<string[]> {
  const out: string[] = [];
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    if (entry.name.startsWith(".") || entry.name === "node_modules") continue;
    const path = join(dir, entry.name);
    if (entry.isDirectory()) out.push(...(await walk(path)));
    else out.push(path);
  }
  return out;
}

async function writeOut(path: string, content: string) {
  await mkdir(dirname(path), { recursive: true });
  await writeFile(path, content);
}

async function copyIfExists(from: string, to: string) {
  try {
    await stat(from);
    await mkdir(dirname(to), { recursive: true });
    await copyFile(from, to);
  } catch {}
}

function capitalize(s: string): string {
  return s.charAt(0).toUpperCase() + s.slice(1);
}
