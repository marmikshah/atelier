import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { composite, encodeGIF, recipe, remixURL, testedVersion, type Sprite } from './remix.ts';
import type { Dataset } from './comparison.ts';

const source = new URL('../../../showcase/', import.meta.url);
const data: Dataset = JSON.parse(readFileSync(new URL('runs.json', source), 'utf8'));
const sprites: Record<string, Record<string, Sprite>> = Object.fromEntries(
  data.models.map((model) => [
    model,
    JSON.parse(
      readFileSync(new URL('../../public/remix/' + model + '.json', import.meta.url), 'utf8'),
    ),
  ]),
);

test('each gallery recipe has matching, bounded remix layers and a working link', () => {
  for (const run of data.runs) {
    const s = sprites[run.model][run.task];
    assert.equal(
      s.source,
      createHash('sha256')
        .update(readFileSync(new URL(run.replay, source)))
        .digest('hex'),
      'Regenerate the gallery layers with tools/remix.py',
    );
    const link = new URL(remixURL(run), 'https://example.com/atelier/');
    assert.equal(link.pathname, '/atelier/remix.html');
    assert.equal(link.searchParams.get('model'), run.model);
    assert.equal(link.searchParams.get('task'), run.task);
    assert.ok(s.colors.length <= 6);
    for (const layer of s.layers) {
      assert.equal(layer.frames.length, run.frames);
      for (const ref of layer.frames) {
        if (ref === null) continue;
        const { rows, x, y } = s.tiles[ref];
        assert.ok(x >= 0 && y >= 0 && y + rows.length <= s.height);
        for (const row of rows) assert.ok(x + row.length <= s.width);
      }
    }
    const frames = composite(
      s,
      s.layers.map(() => true),
    );
    assert.ok(frames.every((f) => f.every((pixel) => pixel <= s.colors.length)));
  }
  assert.equal(data.runs.filter((run) => testedVersion(run) === '0.4.0').length, 9);
});
test('downloads reflect timing and visibility and preserve editable hidden cels', () => {
  const s = sprites['opus-5.5-xhigh'].torch;
  const visible = s.layers.map((_, i) => i !== 0);
  const frames = composite(s, visible);
  assert.notDeepEqual(
    frames,
    composite(
      s,
      s.layers.map(() => true),
    ),
  );
  const colors = s.colors.map(() => '#abcdef');
  const bytes = encodeGIF(s, frames, colors, 50);
  assert.equal(Buffer.from(bytes.slice(0, 6)).toString(), 'GIF89a');
  const ops = recipe(s, 'test', colors, visible, 50)
    .trim()
    .split('\n')
    .map((line) => JSON.parse(line));
  assert.deepEqual(ops[1].arguments.colors, ['#abcdef']);
  assert.ok(ops.some((o) => o.arguments.duration_ms === 50 && o.arguments.count === 10));
  assert.ok(ops.some((o) => o.name === 'doc_paint_grid' && o.arguments.layer === 0));
  assert.ok(ops.some((o) => o.arguments.visible === false && o.arguments.index === 0));
});
