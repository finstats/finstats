// /pipeline: what is coming in. One page, a tab per question: what did people ask for, what airs when, what is arriving
// right now. A tab exists only when a connected service can answer it and the viewer may see it.

import type { ComponentType } from 'react';
import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty';
import { Icon } from '@/components/ui/icon';
import { PageHeader } from '@/components/ui/page-header';
import { useTitle } from '@/lib/hooks';
import { t } from '@/lib/i18n';
import type { PageProps, Prefetch } from '@/lib/router';
import { can, isAdmin, type Permission, state } from '@/lib/state';
import { DownloadsTab } from '@/pages/pipeline/downloads';
import { prefetchRequests, RequestsTab } from '@/pages/pipeline/requests';
import { prefetchUpcoming, UpcomingTab } from '@/pages/pipeline/upcoming';

interface Tab {
  key: string;
  label: string;
  /** The line under the page's name. */
  sub: string;
  /** What a connected service must be able to answer. */
  feature: string;
  perm?: Permission;
  Content: ComponentType<{ query: URLSearchParams }>;
  prefetch?: Prefetch;
}

const TABS: Tab[] = [
  {
    key: 'requests',
    label: t('pages.pipeline.tabs.requests.label'),
    sub: t('pages.pipeline.tabs.requests.sub'),
    feature: 'requests',
    Content: RequestsTab,
    prefetch: prefetchRequests,
  },
  {
    key: 'upcoming',
    label: t('pages.pipeline.tabs.upcoming.label'),
    sub: t('pages.pipeline.tabs.upcoming.sub'),
    feature: 'upcoming',
    Content: UpcomingTab,
    prefetch: prefetchUpcoming,
  },
  // Never prefetched: it is live, and asking in advance would keep three services busy for a page nobody opened.
  {
    key: 'downloads',
    label: t('pages.pipeline.tabs.downloads.label'),
    sub: t('pages.pipeline.tabs.downloads.sub'),
    feature: 'downloads',
    perm: 'see_downloads',
    Content: DownloadsTab,
  },
];

export const pipelineTabs = () => TABS.filter((tab) => state.user?.features?.[tab.feature] && (!tab.perm || can(tab.perm)));
/** In the menu as soon as a service can answer something, and always for an administrator, who is the only person who can
 *  connect one. A page that can only be reached by typing its address is a page nobody finds. */
export const hasPipeline = () => pipelineTabs().length > 0 || isAdmin();

const tabOf = (tabs: Tab[], query: URLSearchParams) => tabs.find((tab) => tab.key === query.get('tab')) ?? tabs[0];

export const prefetchPipeline: Prefetch = (at) => tabOf(pipelineTabs(), at.query)?.prefetch?.(at) ?? [];

export function PipelinePage({ query }: PageProps) {
  const tabs = pipelineTabs();
  const tab = tabOf(tabs, query);
  useTitle(tab ? `${tab.label} · ${t('nav.pipeline')}` : t('nav.pipeline'));

  if (!tab) return <NothingConnected />;
  return (
    <>
      <PageHeader title={t('nav.pipeline')} sub={tab.sub} />
      {tabs.length > 1 && <TabBar tabs={tabs} current={tab} />}
      <tab.Content query={query} />
    </>
  );
}

function TabBar({ tabs, current }: { tabs: Tab[]; current: Tab }) {
  return (
    <nav className="fui-segmented entity-tabs" aria-label={t('pages.pipeline.sections_aria')}>
      {tabs.map((tab) => (
        <a
          key={tab.key}
          className="fui-segmented__option"
          href={`/pipeline?tab=${tab.key}`}
          aria-current={tab === current ? 'page' : undefined}
        >
          {tab.label}
        </a>
      ))}
    </nav>
  );
}

function NothingConnected() {
  const connect = isAdmin() && (
    <Button variant="primary" href="/settings/connections">
      <Icon name="plus" size={14} />
      {t('pages.pipeline.add_connection')}
    </Button>
  );
  return (
    <>
      <PageHeader title={t('nav.pipeline')} sub={t('pages.pipeline.sub')} />
      <EmptyState title={t('pages.pipeline.nothing_connected')} action={connect}>
        {t('pages.pipeline.nothing_connected_sub')}
      </EmptyState>
    </>
  );
}
