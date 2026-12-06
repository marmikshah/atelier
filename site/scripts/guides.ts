import { globSync, readFileSync } from 'node:fs';
import { posix, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import GithubSlugger from 'github-slugger';
import MarkdownIt from 'markdown-it';
import { guideFile, guideId, guideURL, repository } from '../src/lib/navigation.ts';

export const root = fileURLToPath(new URL('../../', import.meta.url));
const guideSources = [
  'CONTRIBUTING.md',
  'docs/*.md',
  'showcase/README.md',
  'showcase/projects/*/README.md',
];

function destination(source: string, href: string, base: string) {
  if (/^(?:#|\/|[\w+.-]+:)/.test(href)) return href;
  const target = new URL(href, `https://repo.local/${source}`);
  const path = target.pathname.slice(1);
  const id = guideId(path.endsWith('/') ? `${path}README.md` : path);
  if (id) return `${guideURL(id, base)}${target.search}${target.hash}`;
  if (path.startsWith('showcase/') && !path.endsWith('/'))
    return `${base}${path}${target.search}${target.hash}`;
  const kind = path.endsWith('/') ? 'tree' : 'blob';
  return `${repository}/${kind}/master/${path}${target.search}${target.hash}`;
}

/** Build from the same Markdown that people read on GitHub. Raw HTML is disabled. */
export function renderGuide(source: string, markdown: string) {
  const id = guideId(source);
  if (!id) throw new Error(`Unknown guide location: ${source}`);
  const file = guideFile(id);
  const base = (posix.relative(posix.dirname(file), '.') || '.') + '/';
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
      if (typeof url === 'string') child.attrSet(attribute, destination(source, url, base));
    }
  }
  if (!title) throw new Error(`Guide needs a level-one heading: ${source}`);
  return { id, title, source, file, base, html: md.renderer.render(tokens, md.options, {}) };
}

export type Guide = ReturnType<typeof renderGuide>;

export function readGuides() {
  return globSync(guideSources, { cwd: root })
    .map((source) => source.split(sep).join('/'))
    .sort()
    .map((source) => renderGuide(source, readFileSync(resolve(root, source), 'utf8')));
}
