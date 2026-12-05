import { Check, Copy } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';

export function ReplayCommand({ task, compact = false }: { task: string; compact?: boolean }) {
  const command = `atelier replay ${task}.recipe --export ${task}.gif`;
  const [status, setStatus] = useState<'ready' | 'copied' | 'select'>('ready');
  const label = status === 'copied' ? 'Copied' : 'Copy command';
  const input = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (status === 'select') {
      input.current?.focus();
      input.current?.select();
    }
  }, [status]);

  async function copy() {
    try {
      await navigator.clipboard.writeText(command);
      setStatus('copied');
    } catch {
      setStatus('select');
      input.current?.select();
    }
  }

  return (
    <div className={compact ? 'replay-command compact' : 'replay-command'}>
      {(!compact || status === 'select') && (
        <input
          ref={input}
          value={command}
          readOnly
          aria-label="Replay command"
          onFocus={(event) => event.target.select()}
        />
      )}
      <button
        type="button"
        className={compact ? 'icon-button' : 'button'}
        onClick={copy}
        title={command}
        aria-label={`${label} for ${task} replay`}
      >
        {status === 'copied' ? (
          <Check size={14} aria-hidden="true" />
        ) : (
          <Copy size={14} aria-hidden="true" />
        )}
        {!compact && label}
      </button>
      <span className={status === 'select' ? 'subtle' : 'visually-hidden'} role="status">
        {status === 'copied'
          ? 'Replay command copied'
          : status === 'select'
            ? 'Select and copy the command.'
            : ''}
      </span>
    </div>
  );
}
