import { useEffect, useMemo, useRef, useState } from 'react';
import { ChevronLeft, ChevronRight, Download, Pause, Play, RotateCcw } from 'lucide-react';
import { SiteHeader } from '../components/SiteHeader.tsx';
import { data, models } from '../data.ts';
import { title } from '../lib/comparison.ts';
import { composite, encodeGIF, recipe, remixURL, type Sprite } from '../lib/remix.ts';
import './remix.css';

function save(name: string, blob: Blob) {
  const a = document.createElement('a');
  a.href = URL.createObjectURL(blob);
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 30000);
}

function Canvas({
  sprite,
  pixels,
  colors,
}: {
  sprite: Sprite;
  pixels: Uint8Array;
  colors: string[];
}) {
  const ref = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const context = ref.current!.getContext('2d')!;
    context.clearRect(0, 0, sprite.width, sprite.height);
    pixels.forEach((pixel, i) => {
      if (pixel) {
        context.fillStyle = colors[pixel - 1];
        context.fillRect(i % sprite.width, Math.floor(i / sprite.width), 1, 1);
      }
    });
  }, [sprite, pixels, colors]);
  return <canvas width={sprite.width} height={sprite.height} ref={ref} />;
}

const presets = [
  { name: 'Ember', colors: ['#321633', '#812b43', '#cf5034', '#ff9442', '#ffdb63', '#fff5c6'] },
  { name: 'Glacier', colors: ['#101745', '#34498d', '#207bbb', '#54ccde', '#a4f9fa', '#ffffff'] },
  { name: 'Moss', colors: ['#12222d', '#21443a', '#387e51', '#9bc344', '#e7df75', '#fffacc'] },
];
function Editor({ sprite, task }: { sprite: Sprite; task: string }) {
  const [playing, setPlaying] = useState(
    () => !window.matchMedia('(prefers-reduced-motion: reduce)').matches,
  );
  const [index, setIndex] = useState(0);
  const [delay, setDelay] = useState(100);
  const [colors, setColors] = useState(sprite.colors);
  const [visible, setVisible] = useState(sprite.layers.map(() => true));
  const frames = useMemo(() => composite(sprite, visible), [sprite, visible]);
  const name = task + '-remix';
  useEffect(() => {
    if (!playing) return;
    const id = window.setInterval(() => setIndex((i) => (i + 1) % frames.length), delay);
    return () => window.clearInterval(id);
  }, [playing, frames.length, delay]);
  function select(i: number) {
    setPlaying(false);
    setIndex((i + frames.length) % frames.length);
  }
  function reset() {
    setIndex(0);
    setColors(sprite.colors);
    setVisible(sprite.layers.map(() => true));
    setDelay(100);
  }
  return (
    <div className="remix-editor">
      <section aria-label="Animation preview">
        <div className="remix-stage" role="img" aria-label={title(task) + ' preview'}>
          <Canvas sprite={sprite} pixels={frames[index]} colors={colors} />
          <span>
            {sprite.width} × {sprite.height} px
          </span>
          {!visible.some(Boolean) && <strong>All layers hidden</strong>}
        </div>
        <div className="transport">
          <button aria-label="Previous frame" onClick={() => select(index - 1)}>
            <ChevronLeft />
          </button>
          <button aria-label={playing ? 'Pause' : 'Play'} onClick={() => setPlaying(!playing)}>
            {playing ? <Pause /> : <Play />}
          </button>
          <button aria-label="Next frame" onClick={() => select(index + 1)}>
            <ChevronRight />
          </button>
          <span>
            {index + 1} / {frames.length}
          </span>
          <label>
            Speed{' '}
            <select value={delay} onChange={(e) => setDelay(Number(e.target.value))}>
              {[400, 200, 100, 80, 50, 40].map((d) => (
                <option key={d} value={d}>
                  {100 / d}×
                </option>
              ))}
            </select>
          </label>
        </div>
        <div className="filmstrip">
          {frames.map((pixels, i) => (
            <button
              key={i}
              aria-label={'Frame ' + (i + 1)}
              aria-pressed={index === i}
              onClick={() => select(i)}
            >
              <Canvas sprite={sprite} pixels={pixels} colors={colors} />
            </button>
          ))}
        </div>
      </section>
      <section className="remix-controls" aria-label="Appearance">
        <div className="remix-row">
          <h2>Palette</h2>
          <button onClick={reset}>
            <RotateCcw size={15} /> Reset all
          </button>
        </div>
        <div className="swatches">
          {colors.map((color, i) => (
            <input
              type="color"
              key={i}
              aria-label={'Color ' + (i + 1)}
              title={color}
              value={color}
              onChange={(e) => setColors(colors.map((c, k) => (k === i ? e.target.value : c)))}
            />
          ))}
        </div>
        <div className="remix-presets">
          {presets.map((p) => (
            <button
              key={p.name}
              onClick={() =>
                setColors(
                  colors.map(
                    (_, i) => p.colors[Math.round((5 * i) / Math.max(1, colors.length - 1))],
                  ),
                )
              }
            >
              {p.name}
            </button>
          ))}
        </div>
        <h2>Layers</h2>
        <div className="layer-list">
          {sprite.layers
            .map((layer, i) => (
              <label key={i}>
                <input
                  type="checkbox"
                  checked={visible[i]}
                  onChange={() => setVisible(visible.map((show, k) => (i === k ? !show : show)))}
                />
                {layer.name}
              </label>
            ))
            .reverse()}
        </div>
        <div className="remix-save">
          <button
            className="action"
            disabled={!visible.some(Boolean)}
            onClick={() =>
              save(
                name + '.gif',
                new Blob([encodeGIF(sprite, frames, colors, delay)], { type: 'image/gif' }),
              )
            }
          >
            <Download size={17} /> GIF
          </button>
          <button
            onClick={() =>
              save(
                name + '.recipe',
                new Blob([recipe(sprite, name, colors, visible, delay)], { type: 'text/plain' }),
              )
            }
          >
            <Download size={17} /> Recipe
          </button>
        </div>
        <p>Save an editable recipe for Atelier 0.4.0 or later. Hidden layers are included.</p>
        <code>atelier replay {name}.recipe</code>
      </section>
    </div>
  );
}

export default function Remix() {
  const query = new URLSearchParams(location.search);
  const [model, setModel] = useState(
    models.find((m) => m.id === query.get('model'))?.id ?? 'opus-5.5-xhigh',
  );
  const [task, setTask] = useState(data.tasks.find((t) => t === query.get('task')) ?? 'cat');
  const [sprites, setSprites] = useState<Record<string, Sprite> | null>(null);
  const [error, setError] = useState(false);
  useEffect(() => {
    history.replaceState(null, '', remixURL({ model, task }));
  }, [model, task]);
  useEffect(() => {
    const controller = new AbortController();
    const signal = controller.signal;
    fetch('./remix/' + model + '.json', { signal })
      .then((r) => {
        if (!r.ok) throw new Error();
        return r.json();
      })
      .then((value) => {
        if (!signal.aborted) setSprites(value);
      })
      .catch(() => {
        if (!signal.aborted) setError(true);
      });
    return () => controller.abort();
  }, [model]);
  return (
    <>
      <SiteHeader current="remix" />
      <main id="content" className="remix">
        <div className="remix-heading">
          <h1>
            Remix <span>studio</span>
          </h1>
          <select aria-label="Artwork" value={task} onChange={(e) => setTask(e.target.value)}>
            {data.tasks.map((t) => (
              <option key={t} value={t}>
                {title(t)}
              </option>
            ))}
          </select>
          <select
            aria-label="Model"
            value={model}
            onChange={(e) => {
              setError(false);
              setSprites(null);
              setModel(e.target.value);
            }}
          >
            {models.map((m) => (
              <option key={m.id} value={m.id}>
                {m.name} · {m.effort}
              </option>
            ))}
          </select>
        </div>
        {sprites?.[task] ? (
          <Editor key={model + task} task={task} sprite={sprites[task]} />
        ) : (
          <p role="status">
            {error || sprites
              ? 'Cannot load this artwork. Try another model or reload the page.'
              : 'Loading layers…'}
          </p>
        )}
        <p>Edits stay in this tab. Download your work before switching artwork or leaving.</p>
      </main>
    </>
  );
}
