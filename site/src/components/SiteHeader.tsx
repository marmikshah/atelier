import { ArrowUpRight } from 'lucide-react';
import { guideURL, repository } from '../lib/navigation.ts';

export function SiteHeader({
  current,
  skip = 'content',
  base = './',
}: {
  current: 'home' | 'gallery' | 'guide' | 'remix';
  skip?: string;
  base?: string;
}) {
  return (
    <>
      <a className="skip-link" href={`#${skip}`}>
        Skip to content
      </a>
      <header className="site-header">
        <nav className="site-nav" aria-label="Main navigation">
          <a
            href={base}
            className="site-brand"
            aria-label="Atelier home"
            aria-current={current === 'home' ? 'page' : undefined}
          >
            <img src={`${base}wordmark.png`} width={151} height={48} alt="" />
          </a>
          <a href={`${base}remix.html`} aria-current={current === 'remix' ? 'page' : undefined}>
            Remix
          </a>
          <a href={`${base}gallery.html`} aria-current={current === 'gallery' ? 'page' : undefined}>
            Gallery
          </a>
          <a
            href={guideURL('getting-started', base)}
            aria-current={current === 'guide' ? 'location' : undefined}
          >
            Guides
          </a>
          <a href={repository}>
            GitHub <ArrowUpRight size={14} aria-hidden="true" />
          </a>
        </nav>
      </header>
    </>
  );
}
