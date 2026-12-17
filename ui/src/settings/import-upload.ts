// The file being uploaded to an import, and what the server holds of one half done. Kept outside the page, so an upload
// goes on when another page is opened; one at a time, so there is one of it, and `importer` says whose card it is.

import { api, type ApiError, uploadRaw } from '@/lib/api';
import { t } from '@/lib/i18n';
import { shared, useShared } from '@/lib/store';
import type { Board } from './wiring';

/** A tracker history can be taken from. */
export interface Importer {
  key: string;
  /** The job that reads the file. */
  task: string;
  name: string;
  endpoint: string;
  /** What its file picker offers, and what its file must be called. */
  accept: string;
  pattern: RegExp;
  /** Its people are not Jellyfin's: the upload answers with a wiring board, and the import starts once its wires are drawn. */
  board?: boolean;
  /** "the .jsonl file". */
  file: string;
  title: string;
  sub: string;
  note: string;
  /** How to export from it: the key of each step, and the names in it, as its own (English) pages have them. */
  steps: { key: string; names: string[] }[];
  /** What of the result is told, in order. */
  rows: { key: string; label: string }[];
}

export interface Upload {
  importer: string;
  fileName: string;
  /** Still on its way. */
  active: boolean;
  share: number;
  loaded: number;
  total: number;
  error: string | null;
  /** When it had arrived, for an import that then starts by itself. */
  doneAt: number | null;
  /** When the import before this one began: until that changes, this one has not. */
  startedBefore: number | null;
  abort: () => void;
}
export const upload = shared<Upload | null>(null);

/** What the server holds of an import that takes a board: the board, waiting for its wires, and how many of the last
 *  import's plays somebody else has too, from an import with another wire. */
export interface Held {
  board: Board | null;
  misplaced: number;
}
const NOTHING: Held = { board: null, misplaced: 0 };
const held = shared<Record<string, Held>>({});
export const useHeld = (importer: string): Held => useShared(held)[importer] ?? NOTHING;
const keep = (importer: string, what: Partial<Held>) =>
  held.set({ ...held.get(), [importer]: { ...NOTHING, ...held.get()[importer], ...what } });

/** How often a board came or went by what was done here, rather than by asking. */
let changes = 0;
/** What an upload brought, or what the board's own buttons left. */
export function hold(importer: string, what: Partial<Held>): void {
  changes += 1;
  keep(importer, what);
}

/** Asks what is held: a board left waiting (the page closed half-way through the wiring) is picked up where it was. */
export async function askHeld(importer: Importer): Promise<void> {
  const before = changes;
  try {
    const { board, misplaced } = await api.get(importer.endpoint);
    // A file arrived meanwhile, or its board was put away: the answer is older than that, and would undo it.
    if (changes !== before) return await askHeld(importer);
    keep(importer.key, { board: board || null, misplaced: misplaced || 0 });
  } catch {
    /* the card offers an upload, as if nothing were held */
  }
}

export async function startUpload(
  file: File,
  { key, endpoint, board }: Importer,
  startedBefore: number | null,
): Promise<void> {
  const change = (what: Partial<Upload>) => upload.set({ ...upload.get()!, ...what });
  const { promise, abort } = uploadRaw(endpoint, file, (share, loaded, total) => change({ share, loaded, total }));
  upload.set({
    importer: key,
    fileName: file.name,
    active: true,
    share: 0,
    loaded: 0,
    total: file.size,
    error: null,
    doneAt: null,
    startedBefore,
    abort,
  });
  try {
    const answer = await promise;
    if (board) hold(key, { board: answer?.board || null });
    change({ active: false, doneAt: board ? null : Date.now() });
  } catch (e) {
    change({ active: false, error: whatWentWrong(e as ApiError) });
  }
}

/** Nothing for one that was cancelled. */
function whatWentWrong({ status, message }: ApiError): string | null {
  if (status === -1) return null;
  if (status === 409) return t('settings.import.already_running');
  return status === 413 ? t('settings.import.too_large') : message;
}
