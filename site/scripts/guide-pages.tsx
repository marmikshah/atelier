import { globSync, mkdirSync, unlinkSync, writeFileSync } from 'node:fs';
import { dirname, resolve, sep } from 'node:path';
import { renderToStaticMarkup } from 'react-dom/server';
import { ArrowUpRight } from 'lucide-react';
import { SiteHeader } from '../src/components/SiteHeader.tsx';
import { guideURL, repository } from '../src/lib/navigation.ts';
import { readGuides, root } from './guides.ts';
import type { Guide } from './guides.ts';

const site = resolve(root, 'site');
const siteOrigin = 'https://marmikshah.github.io/atelier/';

function GuidePage({ guide, guides }: { guide: Guide; guides: Guide[] }) {
  const description = `${guide.title} — Atelier documentation and reproducible pixel-art guides.`;
  const canonical = `${siteOrigin}${guide.file}`;
  const ogImage = `${siteOrigin}og-card.png`;
  const sections = [
    {
      label: 'Using Atelier',
      entries: guides.filter((g) => g.source.startsWith('docs/') && g.id !== 'development'),
    },
    {
      label: 'Development',
      entries: guides.filter((g) => ['contributing', 'development'].includes(g.id)),
    },
    { label: 'Artwork', entries: guides.filter((g) => g.source.startsWith('showcase/')) },
  ];
  return (
    <html lang="en">
      <head>
        <meta charSet="UTF-8" />
        <meta name="viewport" content="width=device-width, initial-scale=1.0" />
        <meta name="description" content={description} />
        <meta name="theme-color" content="#141b1d" />
        <link rel="canonical" href={canonical} />
        <meta property="og:type" content="article" />
        <meta property="og:site_name" content="Atelier" />
        <meta property="og:title" content={`${guide.title} · Atelier`} />
        <meta property="og:description" content={description} />
        <meta property="og:url" content={canonical} />
        <meta property="og:image" content={ogImage} />
        <meta property="og:image:width" content="1200" />
        <meta property="og:image:height" content="630" />
        <meta name="twitter:card" content="summary_large_image" />
        <meta name="twitter:title" content={`${guide.title} · Atelier`} />
        <meta name="twitter:description" content={description} />
        <meta name="twitter:image" content={ogImage} />
        <title>{`${guide.title} · Atelier`}</title>
        <link rel="icon" type="image/png" href="/favicon.png" />
        <link rel="stylesheet" href="/src/base.css" />
        <link rel="stylesheet" href="/src/site.css" />
      </head>
      <body data-page="guide">
        <SiteHeader current="guide" base={guide.base} />
        <main className="guide-layout">
          <nav className="guide-nav" aria-label="Guides">
            {sections.map(({ label, entries }) => (
              <div key={label}>
                <h2>{label}</h2>
                {entries.map((entry) => (
                  <a
                    key={entry.id}
                    data-guide={entry.id}
                    href={guideURL(entry.id, guide.base)}
                    aria-current={entry.id === guide.id ? 'page' : undefined}
                  >
                    {entry.title}
                  </a>
                ))}
              </div>
            ))}
          </nav>
          <div className="guide-body" id="content" tabIndex={-1}>
            <article className="prose" dangerouslySetInnerHTML={{ __html: guide.html }} />
            <a
              className="source-link quiet-link"
              href={repository + '/blob/master/' + guide.source}
            >
              View source on GitHub <ArrowUpRight size={14} aria-hidden="true" />
            </a>
          </div>
        </main>
        {guide.id === 'getting-started' && <script type="module" src="/src/legacy-guide.ts" />}
      </body>
    </html>
  );
}

/** Generate Vite's HTML inputs. The deployed pages only need their HTML and CSS. */
export function writeGuidePages() {
  const guides = readGuides();
  const pages = new Set<string>();
  for (const guide of guides) {
    if (pages.has(guide.file)) throw new Error('Duplicate guide URL for ' + guide.source);
    pages.add(guide.file);
    const output = resolve(site, guide.file);
    mkdirSync(dirname(output), { recursive: true });
    writeFileSync(
      output,
      '<!doctype html>\n' + renderToStaticMarkup(<GuidePage guide={guide} guides={guides} />),
    );
  }
  for (const file of globSync('guides/**/*.html', { cwd: site })) {
    if (!pages.has(file.split(sep).join('/'))) unlinkSync(resolve(site, file));
  }
  return [...pages];
}
