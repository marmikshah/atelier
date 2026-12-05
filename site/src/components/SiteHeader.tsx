import { ArrowUpRight } from 'lucide-react';
import wordmark from '../assets/wordmark.png';
import { guideURL, repository } from '../lib/navigation.ts';

export function SiteHeader({
  current,
  skip = 'content',
}: {
  current: 'home' | 'gallery' | 'guide';
  skip?: string;
}) {
  return (
    <>
      <a className="skip-link" href={`#${skip}`}>
        Skip to content
      </a>
      <header className="site-header">
        <nav className="site-nav" aria-label="Main navigation">
          <a
            href="./"
            className="site-brand"
            aria-label="Atelier home"
            aria-current={current === 'home' ? 'page' : undefined}
          >
            <img src={wordmark} width={151} height={48} alt="" />
          </a>
          <a href="./gallery.html" aria-current={current === 'gallery' ? 'page' : undefined}>
            Model gallery
          </a>
          <a
            href={guideURL('getting-started')}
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
