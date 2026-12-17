// What the library is made of (`/api/library/insights`): its files, not its plays. No time range applies to them, so a
// page puts them under a heading of their own.

import { Card, ChartCard } from '@/components/ui/card';
import { EmptyChart } from '@/components/ui/empty';
import { StatTiles } from '@/components/ui/stat-tile';
import { LibBucketList, type LibBucketListProps, type SimpleColumn, SimpleColumns, SimpleColumnsTable } from '@/components/charts';
import { Poster, typed } from '@/components/media';
import { bytes, compact, duration, durationExact, languageName, relTime } from '@/lib/format';
import { lang, t } from '@/lib/i18n';
import type { FileBucket } from '@/lib/types';
import { Figure } from './insights';

interface LibraryFile {
  id?: string | null;
  image_item_id?: string | null;
  name: string;
  type?: string | null;
  year?: number | null;
  size_bytes?: number | null;
  date_created?: number | null;
}

type Counted = 'movies' | 'series' | 'episodes' | 'tracks';

export interface LibraryMakeUp {
  totals?: { files?: number; size_bytes?: number; runtime_s?: number } & Partial<Record<Counted, number>>;
  resolutions?: FileBucket[];
  video_codecs?: FileBucket[];
  video_ranges?: FileBucket[];
  containers?: FileBucket[];
  audio_codecs?: FileBucket[];
  genres?: FileBucket[];
  audio_languages?: FileBucket[];
  subtitle_languages?: FileBucket[];
  decades?: { name: string; count: number }[];
  /** Arrivals in each month, 'YYYY-MM'. */
  added?: { month: string; count: number }[];
  largest?: LibraryFile[];
  unwatched?: { count: number; size_bytes?: number; items?: LibraryFile[] } | null;
}

const shortMonth = new Intl.DateTimeFormat(lang(), { month: 'short', year: '2-digit' });
const longMonth = new Intl.DateTimeFormat(lang(), { month: 'long', year: 'numeric' });
const firstOf = (month: string) => {
  const [year, number] = month.split('-').map(Number);
  return new Date(year || 1970, (number || 1) - 1, 1);
};

/** "hevc" is "HEVC"; a longer name is a word, and stays as it is. */
const upper = (name: string) => (name.length <= 6 ? name.toUpperCase() : name);

/** The heading for how many libraries it is about; none picked is all of them. */
export function libraryInsightsTitle(picked: number): string {
  if (picked === 0) return t('widgets.library.title_yours');
  return picked === 1 ? t('widgets.library.title_this') : t('widgets.library.title_these');
}

export function LibraryInsights({ insights }: { insights: LibraryMakeUp | null | undefined }) {
  if (!insights) return null;
  const { totals, largest, unwatched } = insights;
  if (!totals?.files && !insights.resolutions?.length && !largest?.length) {
    return <p className="np-empty">{t('widgets.library.after_sync')}</p>;
  }

  const video = t('widgets.library.video_files');
  const spoken = !!insights.audio_languages?.length || !!insights.subtitle_languages?.length;

  return (
    <div className="stack">
      <Totals totals={totals} />
      <div className="grid-3">
        <BucketCard title={t('widgets.library.resolutions')} sub={video} buckets={insights.resolutions} />
        <BucketCard title={t('widgets.library.video_codecs')} sub={video} buckets={insights.video_codecs} labelFn={upper} />
        <BucketCard title={t('widgets.library.dynamic_range')} sub={video} buckets={insights.video_ranges} />
      </div>
      <div className="grid-3">
        <BucketCard
          title={t('widgets.library.containers')}
          sub={t('widgets.library.all_files')}
          buckets={insights.containers}
          labelFn={upper}
        />
        <BucketCard
          title={t('widgets.library.audio_codecs')}
          sub={t('widgets.library.first_audio')}
          buckets={insights.audio_codecs}
          labelFn={upper}
        />
        <BucketCard
          title={t('widgets.genres.title')}
          sub={t('widgets.library.movies_and_series')}
          buckets={insights.genres}
          unit={t('widgets.library.titles')}
        />
      </div>
      {spoken && (
        <div className="grid-2">
          <BucketCard
            title={t('widgets.library.audio_languages')}
            sub={t('widgets.library.audio_languages_sub')}
            buckets={insights.audio_languages}
            labelFn={languageName}
          />
          <BucketCard
            title={t('widgets.library.subtitle_languages')}
            sub={t('widgets.library.subtitle_languages_sub')}
            buckets={insights.subtitle_languages}
            labelFn={languageName}
          />
        </div>
      )}
      <div className="grid-2">
        <TitlesChart
          title={t('widgets.library.by_decade')}
          sub={t('widgets.library.by_decade_sub')}
          ariaLabel={t('widgets.library.by_decade_aria')}
          head={[t('widgets.library.decade'), t('widgets.library.titles')]}
          rows={(insights.decades ?? []).map(({ name, count }) => ({ label: name, title: name, value: count }))}
        />
        <TitlesChart
          title={t('widgets.library.added_per_month')}
          sub={t('widgets.library.last_24_months')}
          ariaLabel={t('widgets.library.added_aria')}
          head={[t('widgets.library.month'), t('widgets.library.added_head')]}
          rows={(insights.added ?? []).map(({ month, count }) => ({
            label: shortMonth.format(firstOf(month)),
            title: longMonth.format(firstOf(month)),
            value: count,
          }))}
        />
      </div>
      <div className="grid-2">
        <Card title={t('widgets.library.largest')} sub={t('widgets.library.largest_sub')}>
          <FileList files={largest} empty={t('widgets.library.no_sizes')} />
        </Card>
        <Card
          title={t('widgets.library.never_watched')}
          sub={unwatched && unwatched.count > 0
            ? t('widgets.library.never_watched_sub', { count: unwatched.count, size: bytes(unwatched.size_bytes) })
            : t('widgets.library.all_played')}
        >
          <FileList files={unwatched?.items} empty={t('widgets.library.nothing_unwatched')} showAdded />
          <p className="fui-field__help fui-card__note">{t('widgets.library.played_note')}</p>
        </Card>
      </div>
    </div>
  );
}

const COUNTED: Counted[] = ['movies', 'series', 'episodes', 'tracks'];

function Totals({ totals = {} }: Pick<LibraryMakeUp, 'totals'>) {
  const { files = 0, size_bytes = 0, runtime_s } = totals;
  const counts = COUNTED
    .filter((kind) => (totals[kind] ?? 0) > 0)
    .map((kind) => t(`widgets.library.count.${kind}`, { count: totals[kind] }));
  return (
    <StatTiles three>
      <Figure label={t('widgets.library.files')} value={compact(files)}>{counts.join(' · ')}</Figure>
      <Figure label={t('widgets.library.total_size')} value={bytes(size_bytes)}>
        {files > 0 && size_bytes > 0 && t('widgets.library.per_file', { size: bytes(size_bytes / files) })}
      </Figure>
      <Figure label={t('widgets.library.total_runtime')} value={duration(runtime_s)} title={durationExact(runtime_s)}>
        {t('widgets.library.play_all_once')}
      </Figure>
    </StatTiles>
  );
}

function BucketCard({ title, sub, ...list }: { title: string; sub: string } & LibBucketListProps) {
  return <Card title={title} sub={sub}><LibBucketList {...list} /></Card>;
}

interface TitlesChartProps {
  title: string;
  sub: string;
  ariaLabel: string;
  rows: SimpleColumn[];
  head: [string, string];
}

function TitlesChart({ title, sub, ariaLabel, rows, head }: TitlesChartProps) {
  return (
    <ChartCard
      title={title}
      sub={sub}
      chart={<SimpleColumns rows={rows} unit={(count) => t('terms.title', { count })} ariaLabel={ariaLabel} />}
      table={<SimpleColumnsTable rows={rows} head={head} />}
    />
  );
}

interface FileListProps {
  files: LibraryFile[] | null | undefined;
  empty: string;
  /** When each arrived, under its name. */
  showAdded?: boolean;
}

function FileList({ files, empty, showAdded }: FileListProps) {
  if (!files?.length) return <EmptyChart small>{empty}</EmptyChart>;
  return (
    <ol className="fui-rank-list">
      {files.map((file, i) => (
        <li key={file.id ?? i} className="fui-rank-list__row">
          <span className="fui-rank-list__rank mono">{i + 1}</span>
          <Poster id={file.image_item_id || file.id} name={file.name} size="sm" />
          <div className="fui-rank-list__main">
            {file.id
              ? <a href={`/items/${file.id}`} className="fui-rank-list__name" {...typed(file.type)}>{file.name}</a>
              : <span className="fui-rank-list__name">{file.name}</span>}
            <div className="fui-rank-list__sub">{aboutFile(file, showAdded) || ' '}</div>
          </div>
          <div className="fui-rank-list__nums">
            <span className="mono fui-rank-list__watch">{file.size_bytes ? bytes(file.size_bytes) : '–'}</span>
          </div>
        </li>
      ))}
    </ol>
  );
}

const aboutFile = ({ year, type, date_created }: LibraryFile, showAdded?: boolean) => [
  year,
  type === 'Series' && t('item_type.Series'),
  showAdded && date_created && t('widgets.library.added', { when: relTime(date_created) }),
].filter(Boolean).join(' · ');
