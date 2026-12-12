import { useRef, useState } from 'react';
import { ArrowRight, ArrowUpRight, BookOpen, Check, Code2, Copy, Play, Square } from 'lucide-react';
import anthropicCat from '../assets/cat-opus-5.5-xhigh.png';
import googleCat from '../assets/cat-gemini-4-carbon-high.png';
import openaiCat from '../assets/cat-gpt-6.2-astra-xhigh.png';
import { SiteHeader } from '../components/SiteHeader.tsx';
import { guideURL } from '../lib/navigation.ts';

const projects = `${import.meta.env.BASE_URL}showcase/projects`;
const cats = [
  { provider: 'Anthropic', image: anthropicCat },
  { provider: 'OpenAI', image: openaiCat },
  { provider: 'Google', image: googleCat },
];

const installMethods = [
  {
    id: 'docker',
    label: 'Docker',
    aria: 'Pull the official Atelier Docker image',
    command: 'docker pull ghcr.io/marmikshah/atelier:latest',
  },
  {
    id: 'shell',
    label: 'macOS / Linux',
    aria: 'Install Atelier native binary on macOS or Linux',
    command:
      'curl -fsSL https://github.com/marmikshah/atelier/releases/latest/download/install.sh | sh',
  },
  {
    id: 'windows',
    label: 'Windows',
    aria: 'Install Atelier in PowerShell',
    command: 'irm https://github.com/marmikshah/atelier/releases/latest/download/install.ps1 | iex',
  },
  {
    id: 'cargo',
    label: 'Cargo',
    aria: 'Install Atelier from source with Cargo',
    command: 'cargo install --locked --git https://github.com/marmikshah/atelier atelier',
  },
] as const;

export default function Home() {
  const [playing, setPlaying] = useState(false);
  const [methodId, setMethodId] = useState<(typeof installMethods)[number]['id']>('shell');
  const [copied, setCopied] = useState(false);
  const installInput = useRef<HTMLInputElement>(null);
  const activeInstall = installMethods.find((m) => m.id === methodId) ?? installMethods[0];

  async function copyInstall() {
    try {
      await navigator.clipboard.writeText(activeInstall.command);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2000);
    } catch {
      installInput.current?.focus();
      installInput.current?.select();
    }
  }
  return (
    <>
      <SiteHeader current="home" />
      <main id="content" tabIndex={-1} className="home">
        <section className="intro" aria-labelledby="intro-title">
          <div className="intro-copy">
            <h1 id="intro-title">
              Pixel art from <span>the terminal.</span>
            </h1>
            <p>
              Atelier is an offline editor for layered sprites and animation. Draw from the command
              line or connect an agent through MCP. Your artwork stays on your machine.
            </p>
            <div className="install-box">
              <div className="install-tabs" role="tablist" aria-label="Installation method">
                {installMethods.map((method) => (
                  <button
                    key={method.id}
                    type="button"
                    role="tab"
                    aria-selected={method.id === activeInstall.id}
                    className={
                      method.id === activeInstall.id ? 'install-tab active' : 'install-tab'
                    }
                    onClick={() => {
                      setMethodId(method.id);
                      setCopied(false);
                    }}
                  >
                    {method.label}
                  </button>
                ))}
              </div>
              <div className="install-bar">
                <input
                  ref={installInput}
                  value={activeInstall.command}
                  readOnly
                  aria-label={activeInstall.aria}
                  onFocus={(event) => event.target.select()}
                />
                <button
                  type="button"
                  className="install-copy"
                  onClick={copyInstall}
                  aria-label={copied ? 'Copied install command' : 'Copy install command'}
                >
                  {copied ? (
                    <Check size={15} aria-hidden="true" />
                  ) : (
                    <Copy size={15} aria-hidden="true" />
                  )}
                  <span>{copied ? 'Copied' : 'Copy'}</span>
                </button>
              </div>
            </div>
            <div className="intro-actions">
              <a className="action" href="./remix.html">
                Remix a sprite <ArrowRight size={18} aria-hidden="true" />
              </a>
              <a className="quiet-link" href={guideURL('getting-started')}>
                Try atelier demo <ArrowUpRight size={16} aria-hidden="true" />
              </a>
            </div>
          </div>
          <figure className="featured-work">
            <div className="featured-stage">
              <img
                src={`${projects}/the-saffron-line/${playing ? 'the-saffron-line.gif' : 'poster.png'}`}
                width={576}
                height={352}
                alt="An orange train crossing a stone viaduct above an alpine lake at sunset."
              />
              <button className="playback" type="button" onClick={() => setPlaying(!playing)}>
                {playing ? (
                  <Square size={15} aria-hidden="true" />
                ) : (
                  <Play size={15} aria-hidden="true" />
                )}
                {playing ? 'Stop animation' : 'Play animation'}
              </button>
            </div>
            <figcaption>
              <div>
                <strong>The Saffron Line</strong>
                <span>144 × 88 pixels · 48 frames</span>
              </div>
              <a className="quiet-link" href={guideURL('projects/the-saffron-line')}>
                Open project <ArrowRight size={15} aria-hidden="true" />
              </a>
            </figcaption>
          </figure>
        </section>

        <section className="work-section" id="projects" aria-labelledby="work-title">
          <div className="section-heading">
            <h2 id="work-title">Explore the artwork</h2>
            <a className="quiet-link" href={guideURL('artwork')}>
              Artwork guide <ArrowRight size={15} aria-hidden="true" />
            </a>
          </div>
          <div className="work-grid">
            <a className="work-card" href="./gallery.html?task=cat">
              <div className="cat-lineup" aria-hidden="true">
                {cats.map(({ provider, image }) => (
                  <div key={provider}>
                    <img src={image} alt="" width={96} height={96} loading="lazy" />
                    <span>{provider}</span>
                  </div>
                ))}
              </div>
              <div className="work-caption">
                <div>
                  <h3>One brief, different cats</h3>
                  <p>Compare the original runs, tool calls, and replays.</p>
                </div>
                <ArrowUpRight size={21} aria-hidden="true" />
              </div>
            </a>
            <a className="work-card" href={guideURL('projects/physics-fight')}>
              <img
                className="fight-preview"
                src={`${projects}/physics-fight/poster.png`}
                width={512}
                height={288}
                loading="lazy"
                alt="Two pixel-art fighters facing off in a dark arena."
              />
              <div className="work-caption">
                <div>
                  <h3>Physics Fight</h3>
                  <p>A physics simulation animated through Atelier.</p>
                </div>
                <ArrowUpRight size={21} aria-hidden="true" />
              </div>
            </a>
          </div>
        </section>

        <section className="contributor-section" aria-labelledby="contributor-title">
          <h2 id="contributor-title">Join the community</h2>
          <div className="resource-list">
            <a href="https://github.com/marmikshah/atelier/discussions/categories/show-and-tell">
              <BookOpen aria-hidden="true" />
              <div>
                <strong>Show and tell</strong>
                <span>Share a remix or try the six-colour challenge.</span>
              </div>
              <ArrowUpRight aria-hidden="true" />
            </a>
            <a href={guideURL('running')}>
              <Code2 aria-hidden="true" />
              <div>
                <strong>Connect an agent</strong>
                <span>Set up MCP or use the CLI from a coding agent.</span>
              </div>
              <ArrowRight aria-hidden="true" />
            </a>
            <a href={guideURL('contributing')}>
              <BookOpen aria-hidden="true" />
              <div>
                <strong>Contributor guide</strong>
                <span>Pick a first change and run its checks.</span>
              </div>
              <ArrowRight aria-hidden="true" />
            </a>
            <a href={guideURL('development')}>
              <Code2 aria-hidden="true" />
              <div>
                <strong>Development guide</strong>
                <span>Follow an edit through the code and build the site.</span>
              </div>
              <ArrowRight aria-hidden="true" />
            </a>
          </div>
        </section>
      </main>
    </>
  );
}
