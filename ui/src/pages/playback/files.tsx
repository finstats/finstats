// Files worth a look, from everybody's plays (`/api/stats/files`): the ones that would not play, the ones people rewind,
// and the ones they switch subtitles on for.

import { Card } from '@/components/ui/card';
import { type Column, PlainTable } from '@/components/ui/data-table';
import { RelTime } from '@/components/time';
import { clock, num, oneDecimal, pct } from '@/lib/format';
import { t } from '@/lib/i18n';
import { can } from '@/lib/state';
import type { Stamp } from '@/lib/types';

interface PlayedFile { id: string; name: string; series_name?: string | null; plays: number }
interface Broken extends PlayedFile { users: number; clients?: string[]; last_tried_at?: Stamp | null }
interface Rewound extends PlayedFile { rewinds: number; per_play: number; hot_s?: number | null }
interface Subtitled extends PlayedFile { switched_on: number; share: number; typical_s?: number | null }

export interface PlayedFiles { broken?: Broken[]; rewound?: Rewound[]; subtitled?: Subtitled[] }

/** Each is a card of its own width: five columns do not share a row. */
export function FileCards({ files }: { files: PlayedFiles | null }) {
  if (!files || !can('see_everyone')) return null;
  return (
    <>
      <FilesCard<Broken>
        title={t('pages.playback.broken_title')}
        sub={t('pages.playback.broken_sub')}
        files={files.broken}
        columns={[
          figure('tries', t('pages.playback.tries'), (file) => num(file.plays)),
          figure('people', t('pages.playback.people'), (file) => num(file.users)),
          { key: 'apps', header: t('pages.playback.apps'), cell: (file) => file.clients?.join(', ') || '–' },
          { key: 'last', header: t('pages.playback.last_tried'), cell: (file) => <RelTime at={file.last_tried_at} /> },
        ]}
      />
      <FilesCard<Rewound>
        title={t('pages.playback.rewound_title')}
        sub={t('pages.playback.rewound_sub')}
        files={files.rewound}
        columns={[
          figure('plays', t('pages.playback.plays'), (file) => num(file.plays)),
          figure('rewinds', t('pages.playback.rewinds'), (file) => num(file.rewinds)),
          figure('per_play', t('pages.playback.per_play'), (file) => oneDecimal.format(Number(file.per_play))),
          figure('hot_spot', t('pages.playback.hot_spot'), (file) => place(file.hot_s)),
        ]}
      />
      <FilesCard<Subtitled>
        title={t('pages.playback.subtitled_title')}
        sub={t('pages.playback.subtitled_sub')}
        files={files.subtitled}
        columns={[
          figure('plays', t('pages.playback.plays'), (file) => num(file.plays)),
          figure('switched_on', t('pages.playback.switched_on'), (file) => num(file.switched_on)),
          figure('share', t('pages.playback.share'), (file) => pct(file.share)),
          figure('typically_at', t('pages.playback.typically_at'), (file) => place(file.typical_s)),
        ]}
      />
    </>
  );
}

/** Where in the title. */
const place = (seconds: number | null | undefined) => (seconds == null ? '–' : clock(seconds));

const figure = <File,>(key: string, header: string, cell: (file: File) => string): Column<File> =>
  ({ key, header, cell, align: 'right', className: 'mono' });

interface FilesCardProps<File> { title: string; sub: string; files: File[] | undefined; columns: Column<File>[] }

function FilesCard<File extends PlayedFile>({ title, sub, files, columns }: FilesCardProps<File>) {
  if (!files?.length) return null;
  const nameOf = (file: File) => (file.series_name ? `${file.series_name} · ${file.name}` : file.name);
  const name: Column<File> = {
    key: 'title',
    header: t('plays_table.title'),
    className: 'bucket-name',
    cellProps: (file) => ({ title: nameOf(file) }),
    cell: (file) => <a href={`/items/${file.id}`}>{nameOf(file)}</a>,
  };
  return (
    <Card flush title={title} sub={sub}>
      <PlainTable dense rows={files} rowKey={(file) => file.id} columns={[name, ...columns]} />
    </Card>
  );
}
