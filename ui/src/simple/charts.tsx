// The charts of Simple mode's Graphs: each under its heading, with what it shows in a line, the way a classic stats page
// lays one out.

import type { ReactNode } from 'react';
import { BarChart } from '@/components/ui/bar-chart';
import type { Series } from '@/components/ui/chart';
import { Icon } from '@/components/ui/icon';
import { LineChart } from '@/components/ui/line-chart';
import { cn } from '@/finui/cn';
import type { IconName } from '@/finui/icons';
import { compact } from '@/lib/format';
import { lang, t } from '@/lib/i18n';
import type { ByType, GraphAnswer, Pair, Peaks, Split } from './graphs';
import type { Measure } from './measure';

type Answer<Tab> = Extract<GraphAnswer, { tab: Tab }>;
interface GraphsProps<Tab> { answer: Answer<Tab>; by: Measure }

/** A chart over the panel's whole width. */
export const TALL = 260;

// ---------------------------------------------------------------- words

/** A title or a line worded for the measure, and for the bucket where a series has one: every combination is a sentence
 *  of its own. Past 120 days a series counts weeks, not days, and says so. */
export function graphWords(key: string, by: Measure, bucket?: string): string {
  const of = bucket && `${bucket === 'week' ? 'week' : 'day'}.`;
  return t(`simple.graphs.${key}.${of ?? ''}${by}`);
}

export function lastDays(count: number): string {
  return count === 1 ? t('time.today') : t('simple.graphs.last_n_days', { count });
}
export function lastMonths(count: number): string {
  return count === 1 ? t('simple.graphs.this_month') : t('simple.graphs.last_n_months', { count });
}

const dayFormat = new Intl.DateTimeFormat(lang(), { month: 'short', day: 'numeric' });
const monthFormat = new Intl.DateTimeFormat(lang(), { month: 'short', year: 'numeric' });
const dayLabel = (iso = '') => dayFormat.format(new Date(`${iso}T12:00:00`));
const monthLabel = (month = '') => monthFormat.format(new Date(`${month}-15T12:00:00`));

const weekday = new Intl.DateTimeFormat(lang(), { weekday: 'long', timeZone: 'UTC' });
// Monday first, as the answer has them; 1 January 2024 was a Monday.
const WEEKDAYS = Array.from({ length: 7 }, (_, i) => weekday.format(Date.UTC(2024, 0, 1 + i)));
const HOURS = Array.from({ length: 24 }, (_, i) => String(i).padStart(2, '0'));

/** "41 hrs 18 mins", on an axis and in a tooltip. */
function hoursText(seconds: number): string {
  const minutes = Math.round((seconds || 0) / 60);
  return t('simple.graphs.hm', { hours: Math.floor(minutes / 60), minutes: minutes % 60 });
}
const formatOf = (by: Measure) => (by === 'plays' ? compact : hoursText);
const measured = (by: Measure, pair: Pair | undefined) => pair?.[by === 'plays' ? 0 : 1] ?? 0;

// ---------------------------------------------------------------- the parts a breakdown is split into

type Part = [key: string, name: string];
// As the answer names them, in the order a series takes its colour. The kinds of media are in FinStats' order, so each
// wears the colour it has on every other chart (films, episodes, music, the rest).
const KINDS: Part[] = [
  ['Movie', t('simple.graphs.kind.movies')],
  ['Episode', t('simple.graphs.kind.tv')],
  ['Audio', t('simple.graphs.kind.music')],
  ['Other', t('common.other')],
];
const METHODS: Part[] = [
  ['DirectPlay', t('simple.graphs.method.DirectPlay')],
  ['DirectStream', t('simple.graphs.method.DirectStream')],
  ['Transcode', t('simple.graphs.method.Transcode')],
];

const holds = ({ rows }: Split, key: string) => rows.some((row) => row.by?.[key]?.[0]);

/** Films, TV and music always, each keeping its colour even when it has nothing; the rest only when it holds something. */
export const ALWAYS = KINDS.slice(0, 3);
const kindsIn = (split: Split) => KINDS.filter((kind) => ALWAYS.includes(kind) || holds(split, kind[0]));

/** The play methods that hold anything, in the answer's order; none at all keeps all three. */
export function methodsIn({ keys, rows }: Split): Part[] {
  const named = keys ? keys.flatMap((key) => METHODS.filter((method) => method[0] === key)) : METHODS;
  const held = named.filter(([key]) => holds({ rows }, key));
  return held.length ? held : named;
}

const seriesOf = ({ rows }: Split, parts: Part[], by: Measure): Series[] =>
  parts.map(([key, name]) => ({ name, values: rows.map((row) => measured(by, row.by?.[key])) }));

// ---------------------------------------------------------------- one chart

export interface GraphProps {
  icon: IconName;
  title: string;
  /** What it is of: "Last 30 days". */
  span: string;
  help: string;
  wide?: boolean;
  children: ReactNode;
}

export function Graph({ icon, title, span, help, wide, children }: GraphProps) {
  return (
    <section className={cn('simple-graph', wide && 'simple-graph--wide')}>
      <h2 className="simple-graph__title">
        <Icon name={icon} size={16} />
        <span className="simple-graph__name">{title}</span>
        <small>{span}</small>
      </h2>
      <p className="simple-graph__help">{help}</p>
      {children}
    </section>
  );
}

interface RankedProps extends Omit<GraphProps, 'children'> {
  /** Apps, people or resolutions; null where nobody may ask. */
  split: Split | null;
  parts: (split: Split) => Part[];
  by: Measure;
}

/** A top ten as stacked columns; nothing when there is nobody in it. */
function Ranked({ split, parts, by, ...graph }: RankedProps) {
  if (!split?.rows.length) return null;
  return (
    <Graph {...graph}>
      <BarChart
        categories={split.rows.map((row) => row.name ?? '')}
        format={formatOf(by)}
        series={seriesOf(split, parts(split), by)}
      />
    </Graph>
  );
}

/** Two charts side by side. */
export const Pairs = ({ children }: { children: ReactNode }) => <div className="simple-graphs__pair">{children}</div>;

// ---------------------------------------------------------------- the tabs

export function MediaGraphs({ answer, by }: GraphsProps<'media'>) {
  const { daily, heat, clients, users, days } = answer;
  const span = lastDays(days), kinds = kindsIn(daily);
  return (
    <>
      <Graph
        icon="activity"
        title={graphWords('media_daily', by, daily.bucket)}
        span={span}
        help={graphWords('media_daily_help', by, daily.bucket)}
        wide
      >
        <LineChart
          labels={daily.rows.map((row) => dayLabel(row.date))}
          format={formatOf(by)}
          height={TALL}
          series={seriesOf(daily, kinds, by)}
        />
      </Graph>
      <Pairs>
        <Graph icon="calendar" title={graphWords('weekday', by)} span={span} help={t('simple.graphs.weekday_help')}>
          <BarChart categories={WEEKDAYS} format={formatOf(by)} series={alongAxis(heat.by_type, 'weekday', kinds, by)} />
        </Graph>
        <Graph icon="clock" title={graphWords('hour', by)} span={span} help={t('simple.graphs.hour_help')}>
          <BarChart categories={HOURS} format={formatOf(by)} series={alongAxis(heat.by_type, 'hour', kinds, by)} />
        </Graph>
      </Pairs>
      {hasRows(clients, users) && (
        <Pairs>
          <Ranked
            icon="monitor"
            title={graphWords('top_platforms', by)}
            span={span}
            help={t('simple.graphs.top_platforms_help')}
            split={clients}
            parts={kindsIn}
            by={by}
          />
          <Ranked
            icon="user"
            title={graphWords('top_users', by)}
            span={span}
            help={t('simple.graphs.top_users_help')}
            split={users}
            parts={kindsIn}
            by={by}
          />
        </Pairs>
      )}
    </>
  );
}

const hasRows = (...splits: (Split | null)[]) => splits.some((split) => split?.rows.length);

/** The kinds of media along the week, or the day. */
const alongAxis = (byType: ByType = {}, axis: 'weekday' | 'hour', kinds: Part[], by: Measure): Series[] =>
  kinds.map(([key, name]) => ({ name, values: (byType[key]?.[axis] ?? []).map((pair) => measured(by, pair)) }));

export function StreamGraphs({ answer, by }: GraphsProps<'streams'>) {
  const { daily, peaks, source, stream, clients, users, days } = answer;
  const span = lastDays(days);
  const ranked = { span, parts: methodsIn, by };
  return (
    <>
      <Graph
        icon="video"
        title={graphWords('streams_daily', by, daily.bucket)}
        span={span}
        help={graphWords('streams_daily_help', by, daily.bucket)}
        wide
      >
        <LineChart
          labels={daily.rows.map((row) => dayLabel(row.date))}
          format={formatOf(by)}
          height={TALL}
          series={seriesOf(daily, methodsIn(daily), by)}
        />
      </Graph>
      {!!peaks?.series?.length && <MostAtOnce peaks={peaks} span={span} />}
      {hasRows(source, stream) && (
        <Pairs>
          <Ranked
            {...ranked}
            icon="maximize"
            title={graphWords('source_resolution', by)}
            help={t('simple.graphs.source_resolution_help')}
            split={source}
          />
          <Ranked
            {...ranked}
            icon="maximize"
            title={graphWords('stream_resolution', by)}
            help={t('simple.graphs.stream_resolution_help')}
            split={stream}
          />
        </Pairs>
      )}
      {hasRows(clients, users) && (
        <Pairs>
          <Ranked
            {...ranked}
            icon="monitor"
            title={graphWords('platform_method', by)}
            help={t('simple.graphs.platform_method_help')}
            split={clients}
          />
          <Ranked
            {...ranked}
            icon="user"
            title={graphWords('user_method', by)}
            help={t('simple.graphs.user_method_help')}
            split={users}
          />
        </Pairs>
      )}
    </>
  );
}

/** The most streams there were at one moment of each day, in all and by how they played. */
function MostAtOnce({ peaks, span }: { peaks: Peaks; span: string }) {
  const rows = peaks.series ?? [], weekly = peaks.bucket === 'week';
  return (
    <Graph
      icon="video"
      title={weekly ? t('simple.graphs.concurrent.week') : t('simple.graphs.concurrent.day')}
      span={span}
      help={weekly ? t('simple.graphs.concurrent_help.week') : t('simple.graphs.concurrent_help.day')}
      wide
    >
      <LineChart
        labels={rows.map((row) => dayLabel(row.date))}
        format={compact}
        height={TALL}
        series={[
          ...METHODS.map(([key, name]) => ({ name, values: rows.map((row) => row.by?.[key] ?? 0) })),
          { name: t('simple.graphs.most_at_once'), values: rows.map((row) => row.peak) },
        ]}
      />
    </Graph>
  );
}

export function TotalGraphs({ answer: { monthly, months }, by }: GraphsProps<'totals'>) {
  return (
    <Graph icon="calendar" title={graphWords('monthly', by)} span={lastMonths(months)} help={t('simple.graphs.monthly_help')} wide>
      <BarChart
        categories={monthly.rows.map((row) => monthLabel(row.date))}
        format={formatOf(by)}
        height={TALL}
        series={seriesOf(monthly, kindsIn(monthly), by)}
      />
    </Graph>
  );
}
