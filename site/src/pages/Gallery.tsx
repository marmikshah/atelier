import { useEffect, useMemo, useRef, useState } from 'react';
import { Download, X } from 'lucide-react';
import { asset, briefs, data, models, runsByKey } from '../data.ts';
import {
  defaultState,
  familiesOf,
  selectComparison,
  runsCSV,
  stateURL,
  title,
} from '../lib/comparison.ts';
import type { Run, Sort } from '../lib/comparison.ts';
import { useComparisonState } from '../hooks/useComparisonState.ts';
import { GalleryControls } from '../components/GalleryControls.tsx';
import { RunsTable } from '../components/RunsTable.tsx';
import { RunInspector } from '../components/RunInspector.tsx';
import { Wall } from '../components/Wall.tsx';
import { Modal } from '../components/ui.tsx';
import { SiteHeader } from '../components/SiteHeader.tsx';
import { Methodology } from '../components/Methodology.tsx';
import '../gallery.css';

const count = (value: number, noun: string) => `${value} ${noun}${value === 1 ? '' : 's'}`;

export default function Gallery() {
  const { state, update } = useComparisonState();
  const [methodOpen, setMethodOpen] = useState(window.location.hash === '#about');
  const [brief, setBrief] = useState<string | null>(null);
  const [inspected, setInspected] = useState<Run | null>(null);
  const [share, setShare] = useState('');
  const [copied, setCopied] = useState(false);
  const shareInput = useRef<HTMLInputElement>(null);
  const commandInput = useRef<HTMLInputElement>(null);
  const { selectedModels, selectedTasks, runs, unknown } = useMemo(
    () => selectComparison(data, state, models),
    [state],
  );
  // The pieces in the order they hang, so the inspector can step along the wall.
  const hung = useMemo(() => {
    if (state.view === 'runs') return runs;
    const pair = (model: string, task: string) => runsByKey.get(`${model}/${task}`)!;
    if (state.view === 'artwork')
      return selectedTasks.flatMap((task) => selectedModels.map((model) => pair(model.id, task)));
    return familiesOf(selectedModels).flatMap((family) =>
      selectedModels
        .filter((model) => model.family === family)
        .flatMap((model) => selectedTasks.map((task) => pair(model.id, task))),
    );
  }, [state.view, runs, selectedModels, selectedTasks]);

  const reset = () => {
    const defaults = defaultState(models);
    update({ families: [], efforts: [], models: defaults.models, task: 'all', query: '' });
  };
  const filtered =
    state.families.length > 0 ||
    state.efforts.length > 0 ||
    state.models.length !== models.length ||
    state.task !== 'all' ||
    state.query !== '';
  const sort = (key: Sort) =>
    update({
      sort: key,
      direction:
        state.sort === key
          ? state.direction === 'asc'
            ? 'desc'
            : 'asc'
          : ['calls', 'looks', 'tokens'].includes(key)
            ? 'desc'
            : 'asc',
    });

  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 2500);
    return () => clearTimeout(timer);
  }, [copied]);
  useEffect(() => {
    if (share) {
      shareInput.current?.focus();
      shareInput.current?.select();
    }
  }, [share]);
  useEffect(() => {
    const shortcut = (event: KeyboardEvent) => {
      if (
        (event.metaKey || event.ctrlKey) &&
        event.key.toLowerCase() === 'k' &&
        !methodOpen &&
        !brief &&
        !inspected
      ) {
        event.preventDefault();
        commandInput.current?.focus();
        commandInput.current?.select();
      }
    };
    window.addEventListener('keydown', shortcut);
    return () => window.removeEventListener('keydown', shortcut);
  }, [methodOpen, brief, inspected]);

  async function shareView() {
    const url = stateURL(state, models, window.location.href);
    url.hash = 'gallery';
    window.history.replaceState(null, '', url);
    setShare('');
    try {
      await navigator.clipboard.writeText(url.href);
      setCopied(true);
    } catch {
      setShare(url.href);
    }
  }
  function exportCSV() {
    const url = URL.createObjectURL(
      new Blob([runsCSV(runs, window.location.href)], { type: 'text/csv;charset=utf-8' }),
    );
    const link = document.createElement('a');
    link.href = url;
    link.download = 'atelier-runs.csv';
    link.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  }

  return (
    <>
      <SiteHeader current="gallery" skip="gallery" />
      <main className="gallery-page">
        <div className="gallery-intro">
          <div>
            <h1>Model gallery</h1>
            <p>Compare each model’s response to the same pixel-art brief.</p>
          </div>
          <div className="gallery-summary">
            <span>
              {models.length} models · {data.tasks.length} briefs · {data.runs.length} runs
            </span>
            <button type="button" className="text-button" onClick={() => setMethodOpen(true)}>
              Read the methodology
            </button>
          </div>
        </div>
        <section
          className="gallery"
          id="gallery"
          tabIndex={-1}
          aria-label="Comparison controls and artwork"
        >
          <GalleryControls
            state={state}
            update={update}
            commandInput={commandInput}
            unknown={unknown}
            copied={copied}
            hasRuns={runs.length > 0}
            shareView={shareView}
            exportCSV={exportCSV}
          />
          <p className="result-count" id="result-count" role="status">
            <strong>{count(runs.length, state.view === 'runs' ? 'run' : 'piece')}</strong>
            <span>
              {count(selectedModels.length, 'model')} × {count(selectedTasks.length, 'brief')}
            </span>
            {filtered && (
              <button type="button" className="text-button" onClick={reset}>
                Reset
              </button>
            )}
          </p>
          {share && (
            <div className="share-fallback">
              <label htmlFor="share-url">Copy this link to share your view</label>
              <input ref={shareInput} id="share-url" value={share} readOnly />
              <button
                type="button"
                className="icon-button"
                onClick={() => setShare('')}
                aria-label="Dismiss share link"
              >
                <X size={15} aria-hidden="true" />
              </button>
            </div>
          )}
          <span role="status" className="visually-hidden">
            {copied ? 'View link copied to clipboard' : ''}
          </span>
          {runs.length ? (
            <div
              className={`wall-scroll ground-${state.background}`}
              tabIndex={0}
              aria-label="Scrollable gallery"
            >
              {state.view === 'runs' ? (
                <RunsTable
                  runs={runs}
                  models={models}
                  state={state}
                  sort={sort}
                  inspect={setInspected}
                />
              ) : (
                <Wall
                  by={state.view === 'artwork' ? 'brief' : 'model'}
                  models={selectedModels}
                  tasks={selectedTasks}
                  zoom={state.zoom}
                  stats={state.stats}
                  inspect={setInspected}
                  openBrief={setBrief}
                  hideModel={(id) =>
                    update({ models: state.models.filter((model) => model !== id) })
                  }
                />
              )}
            </div>
          ) : (
            <div className="empty-state">
              <h2>Nothing here</h2>
              <p>No runs match this selection.</p>
              <button type="button" className="button button-primary" onClick={reset}>
                Show everything
              </button>
            </div>
          )}
          <p className="wall-note">
            {state.view === 'runs' || state.stats
              ? '— means the client did not report a total. '
              : 'Select any piece to see its run, brief, and replay. '}
            Every piece is ten frames, looping once a second.
          </p>
        </section>
      </main>
      <RunInspector
        run={inspected}
        runs={hung}
        inspect={setInspected}
        close={() => setInspected(null)}
      />
      <Modal
        open={Boolean(brief)}
        onOpenChange={(open) => {
          if (!open) setBrief(null);
        }}
        title={brief ? title(brief) : 'Frozen brief'}
        label="The brief every model received"
        description="The exact frozen prompt used for this artwork."
      >
        {brief && (
          <div className="brief-modal">
            <blockquote>{briefs[brief]}</blockquote>
            <a className="button" href={asset(`tasks/${brief}.txt`)} download>
              <Download size={14} aria-hidden="true" />
              Download brief
            </a>
          </div>
        )}
      </Modal>
      <Methodology open={methodOpen} onOpenChange={setMethodOpen} />
    </>
  );
}
