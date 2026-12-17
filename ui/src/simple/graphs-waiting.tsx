import { ChartFigure, Legend } from '@/components/ui/chart';
import { SkeletonBlock } from '@/components/ui/skeleton';
import { t } from '@/lib/i18n';
import { can } from '@/lib/state';
import { ALWAYS, Graph, type GraphProps, graphWords, lastDays, lastMonths, methodsIn, Pairs, TALL } from './charts';
import type { GraphScope } from './graphs';

type Coming = Pick<GraphProps, 'icon' | 'title' | 'help' | 'wide'>;

/** The tab's charts before their answers: their own headings, and a block where each will be drawn. */
export function GraphsWaiting({ scope: { tab, days, months, by } }: { scope: GraphScope }) {
  const span = tab === 'totals' ? lastMonths(months) : lastDays(days);
  const bucket = days > 120 ? 'week' : 'day';   // as the server counts them
  const parts = tab === 'streams' ? methodsIn({ rows: [] }) : ALWAYS;
  const coming = (graph: Coming) => (
    <Graph key={graph.title} span={span} {...graph}>
      <ChartFigure legend={<Legend items={parts.map(([, name]) => ({ name }))} />}>
        <SkeletonBlock height={graph.wide ? TALL : 220} />
      </ChartFigure>
    </Graph>
  );

  if (tab === 'totals') {
    return coming({ icon: 'calendar', title: graphWords('monthly', by), help: t('simple.graphs.monthly_help'), wide: true });
  }
  if (tab === 'streams') {
    return (
      <>
        {coming({
          icon: 'video',
          title: graphWords('streams_daily', by, bucket),
          help: graphWords('streams_daily_help', by, bucket),
          wide: true,
        })}
        {coming({
          icon: 'video',
          title: bucket === 'week' ? t('simple.graphs.concurrent.week') : t('simple.graphs.concurrent.day'),
          help: bucket === 'week' ? t('simple.graphs.concurrent_help.week') : t('simple.graphs.concurrent_help.day'),
          wide: true,
        })}
        <Pairs>
          {coming({ icon: 'maximize', title: graphWords('source_resolution', by), help: t('simple.graphs.source_resolution_help') })}
          {coming({ icon: 'maximize', title: graphWords('stream_resolution', by), help: t('simple.graphs.stream_resolution_help') })}
        </Pairs>
        <Pairs>
          {coming({ icon: 'monitor', title: graphWords('platform_method', by), help: t('simple.graphs.platform_method_help') })}
          {can('see_everyone') && coming({ icon: 'user', title: graphWords('user_method', by), help: t('simple.graphs.user_method_help') })}
        </Pairs>
      </>
    );
  }
  return (
    <>
      {coming({
        icon: 'activity',
        title: graphWords('media_daily', by, bucket),
        help: graphWords('media_daily_help', by, bucket),
        wide: true,
      })}
      <Pairs>
        {coming({ icon: 'calendar', title: graphWords('weekday', by), help: t('simple.graphs.weekday_help') })}
        {coming({ icon: 'clock', title: graphWords('hour', by), help: t('simple.graphs.hour_help') })}
      </Pairs>
      <Pairs>
        {coming({ icon: 'monitor', title: graphWords('top_platforms', by), help: t('simple.graphs.top_platforms_help') })}
        {can('see_everyone') && coming({ icon: 'user', title: graphWords('top_users', by), help: t('simple.graphs.top_users_help') })}
      </Pairs>
    </>
  );
}
