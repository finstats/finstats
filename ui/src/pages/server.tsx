// /server: what the Jellyfin server itself looks like, and what FinStats has to say about it. One section on screen at a
// time, like Settings.

import { type ComponentType, useEffect } from 'react';
import { RelTime } from '@/components/time';
import { Status } from '@/components/ui/badge';
import { ChipSet } from '@/components/ui/chip';
import { PageHeader } from '@/components/ui/page-header';
import { reveal, type Section as NavSection, SectionLayout, SectionNav } from '@/components/ui/sections';
import { useData, type View } from '@/lib/data';
import { useTitle } from '@/lib/hooks';
import { t, tNode } from '@/lib/i18n';
import type { PageProps, Prefetch } from '@/lib/router';
import { useSection } from '@/lib/sections';
import { isAdmin, state } from '@/lib/state';
import { useKept } from '@/lib/use-kept';
import { AuditSection, prefetchAudit } from '@/pages/audit';
import { CapacitySection, prefetchCapacity } from '@/pages/capacity';
import { LogSection, prefetchEvents } from '@/pages/events';
import { HealthSection, prefetchHealth } from '@/pages/health';
import { loadServer, type ServerDetails } from '@/pages/server/details';
import { DevicesSection } from '@/pages/server/devices';
import { JobsSection } from '@/pages/server/jobs';
import { OverviewSection } from '@/pages/server/overview';
import { PluginsSection } from '@/pages/server/plugins';

export interface SectionProps {
  query: URLSearchParams;
  /** What Jellyfin says of itself, which names the page whatever the section is about. */
  server: View<ServerDetails>;
}

interface ServerSection extends NavSection {
  label: string;
  /** The line under the page's name until the server's own is known. */
  sub: string;
  Content: ComponentType<SectionProps>;
  /** For a section that asks for something of its own rather than the server's details. */
  prefetch?: Prefetch;
  visible?: () => boolean;
}

const SECTIONS: ServerSection[] = [
  {
    key: 'overview',
    label: t('pages.server.sections.overview.label'),
    sub: t('pages.server.sections.overview.sub'),
    icon: 'server',
    Content: OverviewSection,
  },
  {
    key: 'jobs',
    label: t('pages.server.sections.jobs.label'),
    sub: t('pages.server.sections.jobs.sub'),
    icon: 'clock',
    Content: JobsSection,
  },
  {
    key: 'devices',
    label: t('pages.server.sections.devices.label'),
    sub: t('pages.server.sections.devices.sub'),
    icon: 'monitor',
    Content: DevicesSection,
  },
  {
    key: 'plugins',
    label: t('pages.server.sections.plugins.label'),
    sub: t('pages.server.sections.plugins.sub'),
    icon: 'layers',
    Content: PluginsSection,
  },
  // Will it cope: the busiest moments on record, how fast the disks fill, and what that says about the server's settings.
  {
    key: 'capacity',
    label: t('pages.server.sections.capacity.label'),
    sub: t('pages.server.sections.capacity.sub'),
    icon: 'hardDrive',
    Content: CapacitySection,
    prefetch: prefetchCapacity,
  },
  // Not the image's HEALTHCHECK: what is wrong with the files, found by comparing them with their neighbours.
  {
    key: 'health',
    label: t('pages.server.sections.health.label'),
    sub: t('pages.server.sections.health.sub'),
    icon: 'gauge',
    Content: HealthSection,
    prefetch: prefetchHealth,
  },
  {
    key: 'log',
    label: t('pages.server.sections.log.label'),
    sub: t('pages.server.sections.log.sub'),
    icon: 'log',
    Content: LogSection,
    prefetch: prefetchEvents,
  },
  // FinStats' own doings, for administrators: it names who changed what.
  {
    key: 'audit',
    label: t('pages.server.sections.audit.label'),
    sub: t('pages.server.sections.audit.sub'),
    icon: 'shield',
    Content: AuditSection,
    prefetch: prefetchAudit,
    visible: isAdmin,
  },
];

/** When this was one long page, a card was an anchor in it: a link from then still lands. */
const LEGACY = { jobs: 'jobs' };

export const prefetchServer: Prefetch = (at) => {
  const section = SECTIONS.find((s) => s.key === at.params.section);
  return section?.prefetch?.(at) ?? [() => loadServer(at.signal)];
};

export function ServerPage({ params, query }: PageProps) {
  const visible = SECTIONS.filter((section) => section.visible?.() ?? true);
  const section = useSection('/server', params, visible, LEGACY);
  return section && <Server section={section} sections={visible} query={query} />;
}

interface ServerProps {
  section: ServerSection;
  sections: ServerSection[];
  query: URLSearchParams;
}

function Server({ section, sections, query }: ServerProps) {
  useTitle(`${section.label} · ${t('nav.server')}`);
  const server = useData(loadServer);
  const details = useKept(server.data);
  useEffect(revealAnchor, []);

  return (
    <>
      <div>
        {details ? <ServerHeader details={details} /> : <PageHeader title={t('nav.server')} sub={section.sub} />}
      </div>
      <SectionLayout
        nav={<SectionNav base="/server" sections={sections} current={section.key} label={t('pages.server.sections_aria')} />}
      >
        <section.Content query={query} server={server} />
      </SectionLayout>
    </>
  );
}

/** The server by its own name, and what its administrator may want to see to. */
function ServerHeader({ details: { info, fetched_at: at } }: { details: ServerDetails }) {
  const notices = (info?.has_update_available || info?.has_pending_restart) && (
    <ChipSet>
      {info.has_update_available && <Status icon="arrowUp" outlined>{t('pages.server.update_available')}</Status>}
      {info.has_pending_restart && <Status tone="warning" icon="refresh" outlined>{t('pages.server.restart_pending')}</Status>}
    </ChipSet>
  );
  return (
    <PageHeader
      title={info?.server_name || state.status?.server_name || 'Jellyfin'}
      sub={
        <>
          {info?.version ? `Jellyfin ${info.version}` : t('pages.server.your_server')}
          {at && ' '}
          {at && tNode('pages.server.details_from', { when: <RelTime at={at} className="" /> })}
        </>
      }
      right={notices}
    />
  );
}

function revealAnchor() {
  const id = location.hash.slice(1);
  if (id) requestAnimationFrame(() => reveal(id));
}
