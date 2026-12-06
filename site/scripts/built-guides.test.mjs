import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { readGuides } from './guides.ts';

test('each guide ships its article and navigation in the initial HTML', () => {
    const dist = new URL('../dist/', import.meta.url);
    for (const guide of readGuides()) {
        const html = readFileSync(new URL(guide.file, dist), 'utf8');
        assert.match(html, /<title>[^<]+ · Atelier<\/title>/, guide.file);
        assert.match(html, /<article\b[^>]*>\s*<h1\b/, guide.file);
        assert.ok(html.includes(`data-guide="${guide.id}"`), guide.file);
        const heading = guide.html.match(/<h1\b[^>]*>[\s\S]*?<\/h1>/)[0];
        assert.ok(html.includes(heading), guide.file);
    }
});
