import assert from 'node:assert/strict';
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { test } from 'node:test';
import { renderGuide } from './guides.ts';
import { legacyGalleryURL, repository } from '../src/lib/navigation.ts';

test('old comparison links keep their filters, fragment and Pages prefix', () => {
  const root = 'https://example.test/atelier/';
  for (const suffix of ['?models=a,b#gallery', '?task=cat', '#about', '#gallery']) {
    assert.equal(legacyGalleryURL(root + suffix)?.href, root + 'gallery.html' + suffix);
  }
  for (const suffix of ['', '?utm_source=news', '#projects']) {
    assert.equal(legacyGalleryURL(root + suffix), undefined);
  }
});

test('canonical Markdown links resolve from a guide to pages, download files and source', () => {
  const guide = renderGuide(
    'docs/running.md',
    [
      '# Running Atelier',
      '## Use the CLI',
      '## Use the CLI',
      '[Develop](development.md#releasing)',
      '[Art](../showcase/projects/the-saffron-line/)',
      '[Pass](../showcase/projects/the-saffron-line/the-saffron-line.json)',
      '[Core](../crates/atelier-core/src/lib.rs)',
      '[Install](../README.md#install)',
      '<script>example()</script>',
    ].join('\n\n'),
  );
  assert.equal(guide.title, 'Running Atelier');
  assert.match(guide.html, /id="use-the-cli-1"/);
  for (const href of [
    './guide.html?doc=development#releasing',
    './guide.html?doc=projects%2Fthe-saffron-line',
    './showcase/projects/the-saffron-line/the-saffron-line.json',
    'https://github.com/marmikshah/atelier/blob/master/crates/atelier-core/src/lib.rs',
    'https://github.com/marmikshah/atelier/blob/master/README.md#install',
  ]) {
    assert.ok(guide.html.includes(`href="${href}"`), href);
  }
  assert.ok(!guide.html.includes('<script>'));
});
test('the published guides link to existing pages, headings, source files and downloads', () => {
  const root = new URL('../../', import.meta.url);
  const sources = [
    'CONTRIBUTING.md',
    'showcase/README.md',
    ...readdirSync(new URL('docs/', root))
      .filter((name) => name.endsWith('.md'))
      .map((name) => `docs/${name}`),
    ...readdirSync(new URL('showcase/projects/', root), { withFileTypes: true })
      .filter((entry) => entry.isDirectory())
      .map((entry) => `showcase/projects/${entry.name}/README.md`),
  ];
  const guides = sources.map((source) =>
    renderGuide(source, readFileSync(new URL(source, root), 'utf8')),
  );
  const local = 'https://site.test/atelier/';
  for (const guide of guides) {
    for (const [, href] of guide.html.matchAll(/(?:href|src)="([^"]+)"/g)) {
      const target = new URL(href, local + 'guide.html?doc=' + encodeURIComponent(guide.id));
      const expected = `${guide.source}: ${href}`;
      if (target.origin === 'https://site.test' && target.pathname === '/atelier/guide.html') {
        const other = guides.find((entry) => entry.id === target.searchParams.get('doc'));
        assert.ok(other, expected);
        if (target.hash)
          assert.ok(
            other.html.includes(`id="${decodeURIComponent(target.hash.slice(1))}"`),
            expected,
          );
      } else if (target.href.startsWith(local + 'showcase/')) {
        assert.ok(
          statSync(new URL(target.pathname.slice('/atelier/'.length), root)).isFile(),
          expected,
        );
      } else {
        for (const kind of ['blob', 'tree']) {
          const prefix = `${repository}/${kind}/master/`;
          if (target.href.startsWith(prefix)) {
            const file = new URL(target.pathname.split('/master/')[1], root);
            const stat = statSync(file, { throwIfNoEntry: false });
            assert.ok(kind === 'tree' ? stat?.isDirectory() : stat?.isFile(), expected);
          }
        }
      }
    }
  }
});
