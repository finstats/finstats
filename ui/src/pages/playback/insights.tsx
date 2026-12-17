// The Playback page's cards from `/api/stats/insights`: how many streams at once, what each client plays directly, and how
// people watch. The page works without any of them.

import { Card, ChartCard } from '@/components/ui/card';
import {
  BucketList, ClientMethods, type ClientMethodsRow, MethodLegend, SimpleColumns, SimpleColumnsTable,
} from '@/components/charts';
import { dateTime, dayLabel, dayLabelLong, num, oneDecimal, pct } from '@/lib/format';
import { t } from '@/lib/i18n';
import { can } from '@/lib/state';
import type { Bucket, Stamp } from '@/lib/types';

interface Concurrency {
  peak?: number | null;
  peak_at?: Stamp | null;
  peak_transcodes?: number;
  bucket?: string;
  series?: { date: string; peak: number }[];
}
interface Behaviour {
  plays_measured?: number;
  avg_pauses?: number | null;
  avg_seeks?: number | null;
  resumed_share?: number | null;
}

export interface PlaybackInsights {
  concurrency?: Concurrency | null;
  client_methods?: ClientMethodsRow[];
  completion?: Bucket[];
  network?: Bucket[];
  behaviour?: Behaviour | null;
}

export function InsightCards({ insights }: { insights: PlaybackInsights | null }) {
  if (!insights) return null;
  const network = can('see_network') && !!insights.network?.length;
  const measured = insights.behaviour?.plays_measured ?? 0;
  return (
    <>
      <ConcurrencyCard concurrency={insights.concurrency ?? {}} />
      <div className="grid-2">
        <Card
          className="card-legend"
          title={t('pages.playback.which_clients')}
          sub={t('pages.playback.which_clients_sub')}
          actions={<MethodLegend />}
        >
          <ClientMethods rows={insights.client_methods} />
        </Card>
        <Card title={t('pages.playback.how_far')} sub={t('pages.playback.how_far_sub')}>
          <BucketList
            buckets={insights.completion}
            labelFn={completionLabel}
            watch={false}
            empty={t('pages.playback.no_video_plays')}
          />
        </Card>
      </div>
      {(network || measured > 0) && (
        <div className="grid-2">
          {network && (
            <Card title={t('pages.playback.network')} sub={t('pages.playback.network_sub')}>
              <BucketList buckets={insights.network} labelFn={networkLabel} />
            </Card>
          )}
          {measured > 0 && (
            <Card title={t('pages.playback.behaviour_title')} sub={t('pages.playback.based_on', { count: measured })}>
              <BehaviourFigures {...insights.behaviour} />
            </Card>
          )}
        </div>
      )}
    </>
  );
}

function ConcurrencyCard({ concurrency }: { concurrency: Concurrency }) {
  const weekly = concurrency.bucket === 'week';
  const rows = (concurrency.series ?? []).map(({ date, peak }) => ({
    label: dayLabel(date),
    title: weekly ? t('pages.playback.week_of', { date: dayLabelLong(date) }) : dayLabelLong(date),
    value: peak,
  }));
  return (
    <ChartCard
      title={t('pages.playback.concurrency_title')}
      sub={peakWords(concurrency, weekly)}
      chart={(
        <SimpleColumns
          rows={rows}
          unit={(count) => `${num(count)} ${t('pages.playback.unit_streams', { count })}`}
          ariaLabel={t('pages.playback.peak_aria')}
          empty={t('plays_table.empty_range')}
        />
      )}
      table={(
        <SimpleColumnsTable
          rows={rows}
          head={[weekly ? t('pages.playback.week_of_head') : t('pages.playback.date'), t('pages.playback.peak_streams')]}
        />
      )}
    />
  );
}

/** "Most at once: 4, on 3 Sep 2026, 21:04 · 2 transcoding". */
function peakWords({ peak, peak_at, peak_transcodes }: Concurrency, weekly: boolean): string {
  const bucket = weekly ? 'week' : 'day';
  if (!peak) return t(`pages.playback.per_${bucket}`);
  const words = peak_at
    ? t(`pages.playback.peak_at_${bucket}`, { peak, when: dateTime(peak_at) })
    : t(`pages.playback.peak_${bucket}`, { peak });
  return peak_transcodes ? `${words} · ${t('pages.playback.peak_transcodes', { count: peak_transcodes })}` : words;
}

const average = (value: number | null | undefined) => (value == null ? '–' : oneDecimal.format(Number(value)));

function BehaviourFigures({ avg_pauses, avg_seeks, resumed_share }: Behaviour) {
  return (
    <dl className="kpis">
      <div><dt>{t('pages.playback.pauses')}</dt><dd className="mono">{average(avg_pauses)}</dd></div>
      <div><dt>{t('pages.playback.skips')}</dt><dd className="mono">{average(avg_seeks)}</dd></div>
      <div><dt>{t('pages.playback.picked_up')}</dt><dd className="mono">{pct(resumed_share)}</dd></div>
    </dl>
  );
}

// The server's own names for them, in English.
const COMPLETION: Record<string, string> = {
  'Under 10%': t('pages.playback.completion.under_10'),
  '10–50%': t('pages.playback.completion.from_10'),
  '50–90%': t('pages.playback.completion.from_50'),
  'Finished (90%+)': t('pages.playback.completion.finished'),
};
const NETWORK: Record<string, string> = {
  Local: t('pages.playback.local'),
  Remote: t('plays_table.remote'),
  Unknown: t('common.unknown'),
};
const completionLabel = (name: string) => COMPLETION[name] ?? name;
const networkLabel = (name: string) => NETWORK[name] ?? name;
