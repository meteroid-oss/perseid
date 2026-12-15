# perseid-docs

Docs sites for APIs whose SDKs [perseid](https://github.com/meteroid-oss/perseid) generates. The
API reference follows the reader's SDK language: signatures, parameter and property names,
samples and return types change with it, in TypeScript, Python, Go, Java, C#, Rust and cURL.

```sh
# The docs model, from perseid.toml
npx perseid-docs build --out reference.json

# The reference as one HTML page
npx perseid-docs page reference.json --out index.html

# A Mintlify site, moved to an Astro project
npx perseid-docs import-mintlify ./docs --out site
```

A site is an Astro project with one integration:

```js
import { defineConfig } from "astro/config";
import perseidDocs from "perseid-docs";

export default defineConfig({
  integrations: [perseidDocs({ title: "Acme" })],
});
```

The API reference is built from `api/openapi.json` and `api/docs-data.json` (what
`perseid docs-data` writes), or from `reference: "reference.json"`.

## URLs

The reference's URLs are Mintlify's, so a site moved from Mintlify keeps its links and search
ranking: `/api-reference/<tag>/<summary>` for an operation (`<method>-<path>` without a summary)
and for a webhook, `<tag>` being the operation's last tag. `import-mintlify` also writes
`trailingSlash: "never"`, Mintlify's style, Mintlify's `redirects` as Astro's, and copies
`snippets/`: React snippets render at build time through `@astrojs/react`, without JavaScript
for the reader. perseid-docs writes Astro's redirects to `_redirects` too, Cloudflare's and
Netlify's format, as 301s.

Links follow Astro's `base` and `trailingSlash`, the reference's and the pages' alike, so a site
can live under a path of another, such as `https://www.acme.com/docs`:

```js
export default defineConfig({
  site: "https://www.acme.com",
  base: "/docs",
  trailingSlash: "never",
  integrations: [perseidDocs({ title: "Acme" })],
});
```

## Languages

The reference shows cURL until the reader picks a language, which it remembers.
`language: "typescript"` shows an SDK's first instead.

## Types

Each model gets a page, which the types of signatures and fields link to. With `models: false`,
it doesn't: operations show each type's fields where they use it, expanded at any depth, as
Scalar and Stripe do, and each operation's Markdown lists the types it uses. A spec with
hundreds of schemas then builds a page per operation and none per schema.

## Icons

`icon` takes a Tabler icon name, a Font Awesome one (Mintlify's default) for the common icons, or
an image path such as `/images/stripe.svg`.

## Diagrams

A ` ```mermaid ` code block renders as a diagram in the site's colours, light or dark. Mermaid
loads only on the pages that have one, and each page's Markdown keeps the diagram's source.

## For agents

Every page has a Markdown twin at its URL plus `.md`. `/llms.txt` lists them, and
`/llms-full.txt` holds them all in one file: every guide, then each operation with its parameters
and cURL sample, its errors in a line each, without types or response examples, which the
operation's own `.md` keeps. `llms: { intro }` puts a paragraph of the site's own at the top of
both. A `public/llms.txt` or `public/llms-full.txt` replaces the generated one.

## A legacy version of the API

`references` adds API references beside the main one, each from its own folder or docs model. A
`legacy` one gets a banner on each page linking to the current reference. Without docs data, it
shows cURL:

```js
perseidDocs({
  title: "Acme",
  references: [{ id: "v1", label: "API v1", api: "api-v1", legacy: true }],
  topics: [
    { label: "Docs", link: "/", items: [/* ... */] },
    { label: "API Reference", link: "/api-reference", items: "reference" },
    { label: "API v1", link: "/api-reference/v1", items: "reference:v1", hidden: true },
  ],
});
```

`hidden: true` leaves a topic out of the header until one of its pages is open: link to it from a
page instead, so an old version stays reachable without competing with the current one.

It lives at `/api-reference/<id>` unless `base` says otherwise. Mintlify files the operations of
every OpenAPI tab in one folder: `operationsBase: "api-reference"` keeps their URLs there, and
an operation whose URL the main reference already has goes under the reference's own `base`, as
Mintlify gives that URL to the first tab. `import-mintlify` writes this for every OpenAPI tab
after the first.

Embedded, from a spec URL alone:

```html
<script src="https://cdn.jsdelivr.net/npm/perseid-docs/dist/embed.js"
        data-spec="https://api.acme.com/openapi.json" data-data="docs-data.json"></script>
```

`perseid-docs/reference` renders the reference to static HTML without a framework.
