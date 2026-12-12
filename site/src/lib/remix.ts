import { GIFEncoder } from 'gifenc/dist/gifenc.esm.js';
import type { Run } from './comparison.ts';

export type Sprite = {
  source: string;
  width: number;
  height: number;
  colors: string[];
  layers: { name: string; frames: (number | null)[] }[];
  tiles: { x: number; y: number; rows: string[] }[];
};

export function remixURL({ model, task }: Pick<Run, 'model' | 'task'>) {
  return './remix.html?' + new URLSearchParams({ model, task });
}

// The published 0.3.0 binary predates nine recipes recorded with a development build.
export function testedVersion({ model, task }: Pick<Run, 'model' | 'task'>) {
  return model === 'gpt-6.3-astra-xhigh' && task !== 'ball' ? '0.4.0' : '0.3.0';
}

export function composite(sprite: Sprite, visible: boolean[]) {
  const { width, height, layers, tiles } = sprite;
  return layers[0].frames.map((_, frame) => {
    const pixels = new Uint8Array(width * height);
    layers.forEach((layer, i) => {
      const ref = layer.frames[frame];
      if (!visible[i] || ref === null) return;
      const tile = tiles[ref];
      tile.rows.forEach((row, y) => {
        for (let x = 0; x < row.length; x++) {
          if (row[x] !== '.') pixels[(y + tile.y) * width + x + tile.x] = row.charCodeAt(x) - 64;
        }
      });
    });
    return pixels;
  });
}

export function encodeGIF(sprite: Sprite, frames: Uint8Array[], colors: string[], delay: number) {
  const encoder = GIFEncoder();
  const palette = [
    [0, 0, 0],
    ...colors.map((color) => [1, 3, 5].map((i) => parseInt(color.slice(i, i + 2), 16))),
  ];
  const width = sprite.width * 4;
  const height = sprite.height * 4;
  for (const frame of frames) {
    const pixels = new Uint8Array(width * height);
    for (let i = 0; i < pixels.length; i++) {
      pixels[i] = frame[Math.floor(i / width / 4) * sprite.width + Math.floor((i % width) / 4)];
    }
    encoder.writeFrame(pixels, width, height, {
      palette,
      delay,
      transparent: true,
      transparentIndex: 0,
      dispose: 2,
      repeat: 0,
    });
  }
  encoder.finish();
  return encoder.bytes();
}

// Save a new layered document. Even hidden cels remain editable after replay.
export function recipe(
  sprite: Sprite,
  name: string,
  colors: string[],
  visible: boolean[],
  delay: number,
) {
  const doc_id = crypto.randomUUID();
  const lines: string[] = [];
  const add = (name: string, args: object) =>
    lines.push(JSON.stringify({ name, arguments: { doc_id, ...args } }));
  add('doc_new', { name, width: sprite.width, height: sprite.height });
  add('doc_palette', { op: 'set', colors: [...new Set(colors)] });
  const legend = Object.fromEntries(colors.map((color, i) => [String.fromCharCode(65 + i), color]));
  const count = sprite.layers[0].frames.length;
  if (count > 1) add('doc_frame', { op: 'add', count: count - 1 });
  add('doc_frame', { op: 'duration', frame: 0, count, duration_ms: delay });
  sprite.layers.forEach(({ name, frames }, layer) => {
    add('doc_layer', layer === 0 ? { op: 'rename', index: 0, name } : { op: 'add', name });
    frames.forEach((ref, frame) => {
      if (ref !== null) add('doc_paint_grid', { layer, frame, legend, ...sprite.tiles[ref] });
    });
    if (!visible[layer]) add('doc_layer', { op: 'set', index: layer, visible: false });
  });
  return lines.join('\n') + '\n';
}
