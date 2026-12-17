// The picker for one title the library does not have: its likeliest places at once, and a search for anything else.

import { useRef, useState } from 'react';
import { Poster } from '@/components/media';
import { Modal } from '@/components/ui/modal';
import { api } from '@/lib/api';
import { useData } from '@/lib/data';
import type { DialogProps } from '@/lib/dialogs';
import { debounce, episodeCode } from '@/lib/format';
import { t } from '@/lib/i18n';

/** A title as the library has it. */
interface Candidate {
  id: string;
  name: string;
  item_type?: string;
  series_name?: string | null;
  season?: number | null;
  episode?: number | null;
  year?: number | null;
}

/** A title plays point at, and the library does not have. */
export interface MissingTitle extends Candidate {
  plays: number;
  /** The trackers its plays came from. */
  sources?: string[];
  suggestions?: Candidate[];
}

/** "The Empire Strikes Back (1980)", "The Grand Tour · S00E05 · A Massive Hunt". */
export function titleWords({ item_type, series_name, season, episode, name, year }: Candidate): string {
  if (item_type === 'Episode') return [series_name, episodeCode(season, episode), name].filter(Boolean).join(' · ');
  return year ? `${name} (${year})` : name;
}

const KINDS: Record<string, string> = { Episode: t('item_type.Episode'), Video: t('settings.missing.video') };

interface LocateDialogProps extends DialogProps {
  title: MissingTitle;
  onLocated: () => void;
}

export function LocateDialog({ open, onClose, title, onLocated }: LocateDialogProps) {
  const input = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState('');
  const [search] = useState(() => debounce(setQuery, 200));
  const [choosing, setChoosing] = useState(false);
  const [error, setError] = useState('');

  const path = `/library/missing/${encodeURIComponent(title.id)}/candidates`;
  const found = useData<{ candidates: Candidate[] }>(
    (signal) => api.get(path, query ? { q: query } : null, { signal }),
    [query],
  );

  async function choose({ id }: Candidate) {
    setError('');
    setChoosing(true);
    try {
      await api.post('/library/locate', { from: title.id, to: id });
      onClose();
      onLocated();
    } catch (e) {
      setError((e as Error).message);
      setChoosing(false);
    }
  }

  return (
    <Modal
      open={open}
      onClose={onClose}
      title={t('settings.missing.where_is', { name: title.name })}
      initialFocus={input}
    >
      <div className="locate-pick">
        <p className="fui-field__help">{whatMoves(title)}</p>
        <input
          ref={input}
          type="search"
          className="fui-field__input"
          placeholder={t('settings.missing.search_placeholder')}
          aria-label={t('settings.missing.search_label')}
          autoComplete="off"
          onChange={(e) => search(e.currentTarget.value.trim())}
        />
        <div className="locate-opts" role="list">
          {found.data?.candidates.map((candidate) => (
            <button
              key={candidate.id}
              type="button"
              className="locate-opt"
              role="listitem"
              data-id={candidate.id}
              disabled={choosing}
              onClick={() => choose(candidate)}
            >
              <Poster id={candidate.id} name={candidate.name} size="xs" />
              <span className="locate-opt-name">{titleWords(candidate)}</span>
              <span className="locate-opt-kind">{KINDS[candidate.item_type ?? ''] ?? t('item_type.Movie')}</span>
            </button>
          ))}
          {found.data?.candidates.length === 0 && (
            <p className="locate-none">
              {query ? t('settings.missing.no_match', { query }) : t('settings.missing.no_likely')}
            </p>
          )}
        </div>
        <p className="wire-error" role="alert">
          {error || found.error?.message}
        </p>
      </div>
    </Modal>
  );
}

function whatMoves({ item_type, series_name, season, episode, plays }: MissingTitle): string {
  if (item_type !== 'Episode') return t('settings.missing.will_move_film', { count: plays });
  return t('settings.missing.will_move', {
    count: plays,
    what: [series_name, episodeCode(season, episode)].filter(Boolean).join(' '),
  });
}
