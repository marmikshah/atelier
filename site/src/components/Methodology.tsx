import { ArrowUpRight, Download } from 'lucide-react';
import { asset, data } from '../data.ts';
import { repository } from '../lib/navigation.ts';
import { Modal } from './ui.tsx';

export function Methodology({
  open,
  onOpenChange,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  return (
    <Modal
      open={open}
      onOpenChange={onOpenChange}
      title="How this was made"
      label="About"
      description="The original methodology, server provenance, and reproduction notes."
      className="method-modal"
    >
      <div className="method-body">
        <p className="method-lede">
          Every model receives the same frozen briefs and creates its artwork through Atelier’s
          editing tools. The gallery shows the original animations, and each one can be rebuilt from
          its recipe.
        </p>
        <section>
          <h3>How the runs were collected</h3>
          <p>{data.method}</p>
        </section>
        <section>
          <h3>Editor &amp; client provenance</h3>
          <p>{data.server}</p>
        </section>
        <section>
          <h3>Reproducing the artwork</h3>
          <p>{data.verified}</p>
          <p>
            Animations loop independently in the browser. Pixel scale uses whole-number
            magnification.
          </p>
        </section>
        <div className="method-download">
          <a className="button button-primary" href={asset('runs.json')} download>
            <Download size={14} aria-hidden="true" />
            Download original data
          </a>
          <a className="text-button" href={repository}>
            Explore Atelier
            <ArrowUpRight size={13} aria-hidden="true" />
          </a>
        </div>
      </div>
    </Modal>
  );
}
