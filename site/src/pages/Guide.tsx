import { useEffect } from 'react';
import { ArrowUpRight } from 'lucide-react';
import { SiteHeader } from '../components/SiteHeader.tsx';
import { guideURL, repository } from '../lib/navigation.ts';
import type { Guide } from '../lib/navigation.ts';

const guides = Object.values(
  import.meta.glob<Guide>(
    [
      '../../../CONTRIBUTING.md',
      '../../../docs/*.md',
      '../../../showcase/README.md',
      '../../../showcase/projects/*/README.md',
    ],
    { query: '?guide', import: 'default', eager: true },
  ),
);
const sections = [
  {
    label: 'Using Atelier',
    entries: guides.filter(
      (guide) => guide.source.startsWith('docs/') && guide.id !== 'development',
    ),
  },
  {
    label: 'Development',
    entries: guides.filter((guide) => ['contributing', 'development'].includes(guide.id)),
  },
  { label: 'Artwork', entries: guides.filter((guide) => guide.source.startsWith('showcase/')) },
];

export default function GuidePage() {
  const id = new URLSearchParams(window.location.search).get('doc') ?? 'getting-started';
  const guide = guides.find((candidate) => candidate.id === id);
  useEffect(() => {
    document.title = `${guide?.title ?? 'Guide unavailable'} · Atelier`;
    const fragment = window.location.hash.slice(1);
    if (!fragment) return;
    // Let the browser's encoded fragment match Unicode heading IDs as well.
    const headings = document.querySelectorAll<HTMLElement>('.prose [id]');
    Array.from(headings)
      .find((heading) => heading.id === fragment || encodeURIComponent(heading.id) === fragment)
      ?.scrollIntoView();
  }, [guide]);
  return (
    <>
      <SiteHeader current="guide" />
      <main className="guide-layout">
        <nav className="guide-nav" aria-label="Guides">
          {sections.map((section) => (
            <div key={section.label}>
              <h2>{section.label}</h2>
              {section.entries.map((entry) => (
                <a
                  key={entry.id}
                  href={guideURL(entry.id)}
                  aria-current={id === entry.id ? 'page' : undefined}
                >
                  {entry.title}
                </a>
              ))}
            </div>
          ))}
        </nav>
        <div className="guide-body" id="content" tabIndex={-1}>
          {guide ? (
            <>
              <article className="prose" dangerouslySetInnerHTML={{ __html: guide.html }} />
              <a
                className="source-link quiet-link"
                href={`${repository}/blob/master/${guide.source}`}
              >
                View source on GitHub <ArrowUpRight size={14} aria-hidden="true" />
              </a>
            </>
          ) : (
            <article className="prose">
              <h1>Guide unavailable</h1>
              <p>
                Choose a guide from the navigation or{' '}
                <a href={guideURL('getting-started')}>start with your first sprite</a>.
              </p>
            </article>
          )}
        </div>
      </main>
    </>
  );
}
