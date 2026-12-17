// Simple mode's Graphs, the set a classic stats server draws, in three tabs. Media Type: plays day by day, by day of the
// week and by hour, and the top ten apps and people, each split into TV, movies and music. Stream Type: the same days and
// the most streams at once each day by how they played, then resolutions, apps and people by how they played. Play
// Totals: month by month. By play count or duration, over the last N days (N months for the totals), for everybody or
// the people chosen (with see_everyone).

import { useState } from 'react';
import { Icon } from '@/components/ui/icon';
import { Segmented } from '@/components/ui/segmented';
import { UserPicker } from '@/components/filters';
import { DataView, useData } from '@/lib/data';
import { useTitle } from '@/lib/hooks';
import { t, tNode } from '@/lib/i18n';
import { type PageProps, type Prefetch, replaceQuery } from '@/lib/router';
import { can } from '@/lib/state';
import { store } from '@/lib/store';
import { MediaGraphs, StreamGraphs, TotalGraphs } from '@/simple/charts';
import {
  addressOf, DAYS_KEY, type GraphAnswer, type GraphScope, graphScope, loadGraphs, MONTHS_KEY, MOST_DAYS, MOST_MONTHS, TABS,
} from '@/simple/graphs';
import { GraphsWaiting } from '@/simple/graphs-waiting';
import { type Measure, MEASURES, saveMeasure } from '@/simple/measure';
import { Tabs } from '@/simple/profile';
import { SpanField } from '@/simple/span-field';

export const prefetchGraphs: Prefetch = ({ query, signal }) => [() => loadGraphs(graphScope(query), signal)];

export function GraphsPage({ query }: PageProps) {
  useTitle(t('simple.nav.graphs'));
  const [scope, setScope] = useState(() => graphScope(query));
  const { tab, days, months, by, users } = scope;
  // Count and duration are the same answers drawn twice: switching draws what is here the other way at once, and asks
  // again for the top tens ranked the other way.
  const view = useData((signal) => loadGraphs(scope, signal), [days, months, by, users]);

  function change(some: Partial<GraphScope>) {
    const next = { ...scope, ...some };
    setScope(next);
    replaceQuery(addressOf(next));
  }

  return (
    <div id="simple-graphs">
      <div className="simple-panel-head">
        <h1 className="simple-page-title"><Icon name="chart" size={22} />{t('simple.nav.graphs')}</h1>
        <div className="simple-head__tools">
          {can('see_everyone') && (
            <div className="simple-history__who">
              <UserPicker value={users} multiple onChange={(chosen) => change({ users: chosen })} />
            </div>
          )}
          <span className="simple-graphs__measure">
            <Segmented
              label={t('simple.graphs.measure')}
              value={by}
              options={MEASURES}
              onChange={(measure) => { saveMeasure(measure); change({ by: measure }); }}
            />
          </span>
          {tab === 'totals'
            ? <MonthsField value={months} onChange={(n) => change({ months: n })} />
            : <DaysField value={days} onChange={(n) => change({ days: n })} />}
        </div>
      </div>
      <div className="simple-panel">
        <Tabs
          className="simple-tabs simple-tabs--boxed"
          label={t('simple.nav.graphs')}
          tabs={TABS.map(({ key, label }) => ({ label, href: tabAddress(key, users), current: key === tab }))}
        />
        <DataView view={view} className="simple-graphs__body" skeleton={<GraphsWaiting scope={scope} />}>
          {(answer) => <Graphs answer={answer} by={by} />}
        </DataView>
      </div>
    </div>
  );
}

/** Another tab, of the same people. */
function tabAddress(tab: string, users: string): string {
  const query = new URLSearchParams({ ...(tab !== 'media' && { tab }), ...(users && { user_id: users }) });
  return query.size ? `/graphs?${query}` : '/graphs';
}

function Graphs({ answer, by }: { answer: GraphAnswer; by: Measure }) {
  if (answer.tab === 'streams') return <StreamGraphs answer={answer} by={by} />;
  if (answer.tab === 'totals') return <TotalGraphs answer={answer} by={by} />;
  return <MediaGraphs answer={answer} by={by} />;
}

// ---------------------------------------------------------------- how far back, each counted and remembered by itself

interface FieldProps { value: number; onChange: (value: number) => void }

function DaysField({ value, onChange }: FieldProps) {
  return (
    <SpanField
      id="simple-graphs-days"
      label={t('simple.home.days_aria')}
      value={value}
      max={MOST_DAYS}
      onChange={(days) => { store.set(DAYS_KEY, String(days)); onChange(days); }}
      sentence={(field) => tNode('simple.home.last_days', { field })}
    />
  );
}

function MonthsField({ value, onChange }: FieldProps) {
  return (
    <SpanField
      id="simple-graphs-days"
      label={t('simple.graphs.months_aria')}
      value={value}
      max={MOST_MONTHS}
      onChange={(months) => { store.set(MONTHS_KEY, String(months)); onChange(months); }}
      sentence={(field) => tNode('simple.graphs.last_months', { field })}
    />
  );
}
