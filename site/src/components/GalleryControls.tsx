import { Check, Download, Link, X } from 'lucide-react';
import type { RefObject } from 'react';
import { models } from '../data.ts';
import { familiesOf, familyName } from '../lib/comparison.ts';
import type { Background, ComparisonState, View } from '../lib/comparison.ts';

type Update = (patch: Partial<ComparisonState>, history?: 'push' | 'replace') => void;
const viewTabs: { id: View; label: string }[] = [
  { id: 'artwork', label: 'By brief' },
  { id: 'models', label: 'By model' },
  { id: 'runs', label: 'Data' },
];
const grounds: { id: Background; label: string }[] = [
  { id: 'grid', label: 'Checker' },
  { id: 'light', label: 'Paper' },
  { id: 'dark', label: 'Ink' },
];

const families = familiesOf(models);
const toggle = (values: string[], value: string) =>
  values.includes(value) ? values.filter((item) => item !== value) : [...values, value];

/** Type a model line, version, effort, provider, or brief to show it. */
function SearchFilter({
  state,
  update,
  input,
  unknown,
}: {
  state: ComparisonState;
  update: Update;
  input: RefObject<HTMLInputElement | null>;
  unknown: string[];
}) {
  return (
    <div className={`command${unknown.length ? ' command-unknown' : ''}`}>
      <span className="command-prompt" aria-hidden="true">
        &gt;
      </span>
      <input
        ref={input}
        type="search"
        id="command"
        aria-label="Show models and briefs by name"
        aria-describedby="command-hint"
        placeholder="haiku / opus xhigh / sonnet, gpt / anthropic cat"
        autoComplete="off"
        spellCheck={false}
        value={state.query}
        onChange={(event) => update({ query: event.target.value }, 'replace')}
      />
      {state.query ? (
        <button
          type="button"
          className="icon-button"
          aria-label="Clear command"
          onClick={() => update({ query: '' })}
        >
          <X size={14} aria-hidden="true" />
        </button>
      ) : (
        <kbd>{navigator.platform.includes('Mac') ? '⌘K' : 'Ctrl K'}</kbd>
      )}
      <p className="command-hint" id="command-hint" role="status">
        {unknown.length > 0 && (
          <>
            No model or brief starts with <b>{unknown.join(', ')}</b>
          </>
        )}
      </p>
    </div>
  );
}

/** One-click model lines, plus the xhigh-only switch. */
function ModelFilters({ state, update }: { state: ComparisonState; update: Update }) {
  return (
    <div className="lines" role="group" aria-label="Model lines">
      <button
        type="button"
        className="chip"
        aria-pressed={!state.families.length}
        onClick={() => update({ families: [] })}
      >
        All
      </button>
      {families.map((family) => {
        const line = models.filter((model) => model.family === family);
        return (
          <button
            type="button"
            key={family}
            className={`chip pigment ${line[0].provider}`}
            data-family={family}
            aria-pressed={state.families.includes(family)}
            title={`${line[0].vendor}: ${line.map((model) => model.name).join(', ')}`}
            onClick={() => update({ families: toggle(state.families, family) })}
          >
            {familyName(family)}
            <small>{line.length}</small>
          </button>
        );
      })}
      <button
        type="button"
        className="chip chip-effort"
        data-effort="xhigh"
        aria-pressed={state.efforts.join() === 'xhigh'}
        title="Show only runs at xhigh effort, the level used for all new runs"
        onClick={() => update({ efforts: state.efforts.join() === 'xhigh' ? [] : ['xhigh'] })}
      >
        xhigh only
      </button>
    </div>
  );
}

interface GalleryControlsProps {
  state: ComparisonState;
  update: Update;
  commandInput: RefObject<HTMLInputElement | null>;
  unknown: string[];
  copied: boolean;
  hasRuns: boolean;
  shareView: () => void;
  exportCSV: () => void;
}
export function GalleryControls({
  state,
  update,
  commandInput,
  unknown,
  copied,
  hasRuns,
  shareView,
  exportCSV,
}: GalleryControlsProps) {
  return (
    <div className="hud">
      <div className="hud-row">
        <SearchFilter state={state} update={update} input={commandInput} unknown={unknown} />
        <div className="view-switch" role="group" aria-label="Arrangement">
          {viewTabs.map(({ id, label }) => (
            <button
              type="button"
              key={id}
              data-view={id}
              aria-pressed={state.view === id}
              onClick={() => update({ view: id })}
            >
              {label}
            </button>
          ))}
        </div>
      </div>
      <div className="hud-row">
        <ModelFilters state={state} update={update} />
        <div className="hud-tools">
          {state.view !== 'runs' && (
            <>
              <label className="select-control">
                Zoom
                <select
                  id="pixel-zoom"
                  aria-label="Pixel zoom"
                  value={state.zoom}
                  onChange={(event) => update({ zoom: Number(event.target.value) })}
                >
                  {[2, 3, 4, 6].map((zoom) => (
                    <option key={zoom} value={zoom}>
                      {zoom}×
                    </option>
                  ))}
                </select>
              </label>
              <div className="ground-controls" role="group" aria-label="Ground behind artwork">
                {grounds.map((ground) => (
                  <button
                    type="button"
                    key={ground.id}
                    data-background={ground.id}
                    aria-label={`${ground.label} ground`}
                    title={`${ground.label} ground`}
                    aria-pressed={state.background === ground.id}
                    onClick={() => update({ background: ground.id })}
                  >
                    <span className={`ground-swatch ground-${ground.id}`} />
                  </button>
                ))}
              </div>
              <label className="check-control">
                <input
                  type="checkbox"
                  id="show-stats"
                  checked={state.stats}
                  onChange={(event) => update({ stats: event.target.checked })}
                />
                Stats
              </label>
            </>
          )}
          <button
            type="button"
            className="tool-button"
            id="share-link"
            aria-label={copied ? 'Link copied' : 'Share this view'}
            title="Copy a link to this view"
            onClick={shareView}
          >
            {copied ? (
              <Check size={14} aria-hidden="true" />
            ) : (
              <Link size={14} aria-hidden="true" />
            )}
            <span>{copied ? 'Copied' : 'Share'}</span>
          </button>
          <button
            type="button"
            className="tool-button"
            id="export-csv"
            title="Download the shown runs as CSV"
            disabled={!hasRuns}
            onClick={exportCSV}
          >
            <Download size={14} aria-hidden="true" />
            <span>CSV</span>
          </button>
        </div>
      </div>
    </div>
  );
}
