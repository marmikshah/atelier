import { readFile } from 'node:fs/promises';
import { relative, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import GithubSlugger from 'github-slugger';
import MarkdownIt from 'markdown-it';
import type { Plugin } from 'vite';
import { guideId, guideURL, repository } from '../src/lib/navigation.ts';
import type { Guide } from '../src/lib/navigation.ts';

const root = fileURLToPath(new URL('../../', import.meta.url));

function destination(source: string, href: string) {
  if (/^(?:#|\/|[\w+.-]+:)/.test(href)) return href;
  const target = new URL(href, `https://repo.local/${source}`);
  const path = target.pathname.slice(1);
  const id = guideId(path.endsWith('/') ? `${path}README.md` : path);
  if (id) return `${guideURL(id)}${target.hash}`;
  if (path.startsWith('showcase/') && !path.endsWith('/'))
    return `./${path}${target.search}${target.hash}`;
  const kind = path.endsWith('/') ? 'tree' : 'blob';
  return `${repository}/${kind}/master/${path}${target.search}${target.hash}`;
}

/** Build from the same Markdown that people read on GitHub. Raw HTML is disabled. */
export function renderGuide(source: string, markdown: string): Guide {
  const id = guideId(source);
  if (!id) throw new Error(`Unknown guide location: ${source}`);
  const md = new MarkdownIt({ html: false });
  const tokens = md.parse(markdown, {});
  const slugger = new GithubSlugger();
  let title = '';
  for (const [index, token] of tokens.entries()) {
    if (token.type === 'heading_open') {
      const heading = tokens[index + 1].content;
      token.attrSet('id', slugger.slug(heading));
      if (token.tag === 'h1' && !title) title = heading;
    }
    for (const child of token.children ?? []) {
      if (child.type !== 'link_open' && child.type !== 'image') continue;
      const attribute = child.type === 'image' ? 'src' : 'href';
      const url = child.attrGet(attribute);
      if (typeof url === 'string') child.attrSet(attribute, destination(source, url));
    }
  }
  if (!title) throw new Error(`Guide needs a level-one heading: ${source}`);
  return { id, title, source, html: md.renderer.render(tokens, md.options, {}) };
}

export function repositoryGuides(): Plugin {
  return {
    name: 'atelier-repository-guides',
    enforce: 'pre',
    async load(id) {
      if (!id.endsWith('?guide')) return;
      const file = id.slice(0, -'?guide'.length);
      const source = relative(root, file).split(sep).join('/');
      if (!guideId(source)) throw new Error(`Unknown guide location: ${source}`);
      this.addWatchFile(file);
      const guide = renderGuide(source, await readFile(file, 'utf8'));
      return `export default ${JSON.stringify(guide)}`;
    },
  };
}
