// What Library health finds, and the words for it.

import { bytes, episodeCode, languageName } from '@/lib/format';
import { lang, t } from '@/lib/i18n';
import type { Stamp } from '@/lib/types';

/** Something somebody can set aside, here or under Capacity. */
export interface Dismissible {
  /** Capacity's begin with `capacity:`. */
  key: string;
  title: string;
  dismissed?: boolean;
  dismissed_at?: Stamp | null;
  dismissed_by?: string | null;
  note?: string | null;
}

export interface Finding extends Dismissible {
  kind: string;
  item_id: string;
  image_item_id?: string | null;
  year?: number | null;
  libraries?: { id: string; name?: string | null }[];
  /** It is no longer in Jellyfin. */
  removed?: boolean;
  found_at: Stamp;
  /** What could be had back by keeping one of the copies. */
  wasted_bytes?: number | null;
  jellyfin_link?: string | null;
  /** What was measured: other things for each kind. */
  evidence?: Record<string, any> | null;
}

/** Each kind as the page names it, with one line saying what it is. In the order the server lists them. */
export const KINDS: Record<string, [label: string, what: string]> = Object.fromEntries(
  ['gap', 'season_drift', 'episode_drift', 'copies', 'versions', 'thin', 'dub', 'unidentified']
    .map((kind) => [kind, [t(`pages.health.kind.${kind}.label`), t(`pages.health.kind.${kind}.what`)]]),
);

// ---------------------------------------------------------------- numbers and lists in words

const [megabits, smallMegabits] = [1, 2].map(
  (digits) => new Intl.NumberFormat(lang(), { minimumFractionDigits: digits, maximumFractionDigits: digits }),
) as [Intl.NumberFormat, Intl.NumberFormat];
const rate = (bps: number) => (bps >= 1e6 ? megabits : smallMegabits).format(bps / 1e6);
const mbps = (bps: number) => `${rate(bps)} Mbps`;

const conjunction = new Intl.ListFormat(lang(), { style: 'long', type: 'conjunction' });
const and = (list: (string | number)[]) => conjunction.format(list.map(String));
const seasonsText = (list: number[]) =>
  t(list.length === 1 ? 'pages.health.words.season' : 'pages.health.words.seasons', { list: and(list) });

/** The first and the last of some episodes in a row. */
type Run = [first: number, last: number];
function runText([first, last]: Run): string {
  if (first === last) return String(first);
  return last === first + 1 ? and([first, last]) : `${first}–${last}`;
}

// ---------------------------------------------------------------- one sentence for each kind

type Evidence = Record<string, any>;

function gap(e: Evidence): string {
  const missing: Run[] = e.missing || [];
  const count = missing.reduce((sum, [first, last]) => sum + last - first + 1, 0);
  // With one hole, the episodes on either side of it; with several, the first and the last there are.
  const [from, to] = missing.length === 1 ? [missing[0]![0] - 1, missing[0]![1] + 1] : [e.from, e.to];
  return t(count === 1 ? 'pages.health.words.gap_one' : 'pages.health.words.gap_many', {
    season: e.season,
    episodes: and(missing.map(runText)),
    from,
    to,
  });
}

/** "Season 2 is 720p, the rest 1080p", for everything the seasons differ in. */
function seasonDrift(e: Evidence): string {
  const seasons: Evidence[] = e.seasons || [];

  return (e.differs || []).map((what: string) => {
    const having = new Map<string, number[]>();
    for (const season of seasons) {
      if (season[what]) having.set(season[what], [...(having.get(season[what]) ?? []), season.season]);
    }
    const looks = [...having];
    const usual = looks.toSorted(([, a], [, b]) => b.length - a.length)[0];
    if (!usual) return '';

    const odd = looks
      .filter((look) => look !== usual)
      .map(([value, list]) => t(
        list.length === 1 ? 'pages.health.words.season_is' : 'pages.health.words.seasons_are',
        { list: and(list), value },
      ))
      .join(', ');
    return t('pages.health.words.the_rest', { odd, usual: usual[0] });
  }).join('. ');
}

function episodeDrift(e: Evidence): string {
  const differs: string[] = e.differs || [];
  return t('pages.health.words.episode_drift', {
    code: episodeCode(e.season, e.episode),
    value: differs.map((what) => e[what]).join(' '),
    season: e.season,
    usual: differs.map((what) => e[`season_${what}`]).join(' '),
  });
}

function copies(e: Evidence, finding: Finding): string {
  const size = bytes(finding.wasted_bytes);
  return Array.isArray(e.files)
    ? t('pages.health.words.copies_files', { count: e.files.length, resolutions: and(e.resolutions || []), size })
    : t('pages.health.words.copies_episodes', { count: e.episodes, size });
}

function versions(e: Evidence): string {
  const resolutions = and(e.resolutions || []);
  return Array.isArray(e.files)
    ? t('pages.health.words.versions_files', { resolutions })
    : t('pages.health.words.versions_episodes', { count: e.episodes, resolutions });
}

function thin(e: Evidence): string {
  if (e.bitrate_bps != null) {
    return t('pages.health.words.thin_file', {
      look: `${e.resolution} ${e.codec}`,
      rate: mbps(e.bitrate_bps),
      usual: mbps(e.threshold_bps),
    });
  }
  const first = e.episodes?.[0] ?? {};
  return t('pages.health.words.thin_season', {
    season: e.season,
    files: e.files,
    count: e.of,
    rate: e.lowest_bps === e.highest_bps ? mbps(e.lowest_bps) : `${rate(e.lowest_bps)}–${mbps(e.highest_bps)}`,
    look: `${first.resolution} ${first.codec}`,
    usual: mbps(first.threshold_bps),
  });
}

function dub(e: Evidence): string {
  const language = String(languageName(e.language) || e.language).replace(/^./, (letter) => letter.toLocaleUpperCase(lang()));
  const partial = (e.partial || []).map(
    (p: Evidence) => t('pages.health.words.dub_partial', { season: p.season, episodes: p.episodes, of: p.of }),
  );
  return [
    t('pages.health.words.dub', { language, full: seasonsText(e.full || []), none: seasonsText(e.none || []) }),
    ...partial,
  ].join(', ');
}

const unidentified = (e: Evidence) =>
  t(e.type === 'Series' ? 'pages.health.words.unidentified_show' : 'pages.health.words.unidentified_film');

const SENTENCES: Record<string, (evidence: Evidence, finding: Finding) => string> = {
  gap,
  season_drift: seasonDrift,
  episode_drift: episodeDrift,
  copies,
  versions,
  thin,
  dub,
  unidentified,
};

/** One line, in numbers, saying what was found. Never a verdict: FinStats cannot know why a file is the way it is. */
export const describe = (finding: Finding): string => SENTENCES[finding.kind]?.(finding.evidence || {}, finding) ?? '';
