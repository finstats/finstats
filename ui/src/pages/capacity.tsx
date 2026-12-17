// Server → Capacity: will this server cope? The busiest moments on record, how fast each disk fills, and what that says
// about the server's own settings. The server works it all out after its reads; this only draws it. FinStats cannot know
// what the machine could do, so nothing here says how many streams it can take: it shows what it has seen.

import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { PlainTable } from '@/components/ui/data-table';
import { EmptyState } from '@/components/ui/empty';
import { Fact, Facts } from '@/components/ui/facts';
import { Icon } from '@/components/ui/icon';
import { SkeletonCard } from '@/components/ui/skeleton';
import { StatTile, StatTiles } from '@/components/ui/stat-tile';
import { cn } from '@/finui/cn';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { bytes, dateOnly, dateTime, num, relTime } from '@/lib/format';
import { t } from '@/lib/i18n';
import type { Prefetch } from '@/lib/router';
import { can } from '@/lib/state';
import type { Stamp } from '@/lib/types';
import { and, type CapacityFinding, describe, monthsLeft } from '@/pages/capacity/words';
import { askDismiss, BringBackButton, SetAside } from '@/pages/health/dismiss';

/** Several streams at once. */
interface Moment {
  at: Stamp;
  streams: number;
  transcodes: number;
  /** Of those, the ones made by hardware, by software, and the ones Jellyfin did not say. */
  hardware: number;
  software: number;
  unsaid: number;
}
interface Disk {
  folders: string[];
  libraries: string[];
  free_bytes: number;
  added_per_month: number;
  months_left?: number | null;
  window_months?: number | null;
  /** Too new to have a pace. */
  young?: boolean;
}
interface Growth { library: string; added_bytes: number; added_per_month: number; young?: boolean }
/** `/api/server/capacity`. */
interface CapacityReport {
  findings?: CapacityFinding[];
  busiest?: Moment[];
  /** The busiest moment of the last `recent_days`. */
  recent?: Moment | null;
  recent_days: number;
  /** Without everyone's plays the server answers the day of a busy moment, not its minute. */
  by_day?: boolean;
  free_space_reported: boolean;
  disks: Disk[];
  growth?: Growth[];
  window_months: number;
}

const loadCapacity = (signal?: AbortSignal): Promise<CapacityReport | null> => api.get('/server/capacity', null, { signal });
export const prefetchCapacity: Prefetch = ({ signal }) => [() => loadCapacity(signal)];

export function CapacitySection() {
  const view = useData(loadCapacity);

  return (
    <div className="fui-sections__body stack">
      <DataView
        view={view}
        className="stack"
        skeleton={<><SkeletonCard height={383} /><SkeletonCard height={181} /></>}
      >
        {(report) => {
          if (!report) return <EmptyState title={t('pages.capacity.empty')}>{t('pages.capacity.empty_sub')}</EmptyState>;
          return (
            <>
              <Findings findings={report.findings ?? []} onChanged={view.reload} />
              <Busiest report={report} />
              {report.free_space_reported
                ? <Disks disks={report.disks} windowMonths={report.window_months} />
                : <LibraryGrowth growth={report.growth ?? []} windowMonths={report.window_months} />}
            </>
          );
        }}
      </DataView>
    </div>
  );
}

// ---------------------------------------------------------------- worth a look

interface FindingsProps {
  findings: CapacityFinding[];
  /** One was set aside, or brought back. */
  onChanged: () => unknown;
}

function Findings({ findings, onChanged }: FindingsProps) {
  if (!findings.length) return null;
  return (
    <Card id="capacity-findings" title={t('pages.capacity.findings.title')} sub={t('pages.capacity.findings.sub')}>
      <ul className="capacity-findings">
        {findings.map((finding) => <FindingRow key={finding.key} finding={finding} onChanged={onChanged} />)}
      </ul>
    </Card>
  );
}

function FindingRow({ finding, onChanged }: { finding: CapacityFinding; onChanged: () => unknown }) {
  const { title, dismissed, dismissed_at, dismissed_by, note, found_at } = finding;
  const when = relTime(dismissed_at);
  return (
    <li className={cn('capacity-finding', dismissed && 'is-aside')}>
      <p className="capacity-finding__title">{title}</p>
      <p className="fui-field__help">{`${describe(finding)}.`}</p>
      {dismissed && (
        <SetAside note={note}>
          {dismissed_by
            ? t('pages.capacity.findings.set_aside_by', { when, name: dismissed_by })
            : t('pages.capacity.findings.set_aside', { when })}
        </SetAside>
      )}
      <p className="muted capacity-finding__found" title={dateTime(found_at)}>
        {t('pages.capacity.findings.found', { when: relTime(found_at) })}
      </p>
      {can('manage') && can('see_server') && (
        <div className="health-actions">
          <FindingButton finding={finding} onDone={onChanged} />
        </div>
      )}
    </li>
  );
}

function FindingButton({ finding, onDone }: { finding: CapacityFinding; onDone: () => unknown }) {
  if (finding.dismissed) {
    return (
      <BringBackButton
        finding={finding}
        onDone={onDone}
        busyLabel={t('pages.capacity.bringing_back')}
        refusal={(error) => t('pages.capacity.bring_back_failed', { error })}
      >
        {t('pages.capacity.findings.bring_back')}
      </BringBackButton>
    );
  }
  return (
    <Button size="sm" onClick={() => askDismiss({ finding, line: describe(finding), onDone })}>
      <Icon name="check" size={13} />
      {t('pages.capacity.findings.dismiss')}
    </Button>
  );
}

// ---------------------------------------------------------------- the busiest moments

function Busiest({ report }: { report: CapacityReport }) {
  const { busiest = [], recent, recent_days: days, by_day: byDay } = report;
  const when = (at: Stamp) => (byDay ? dateOnly(at) : relTime(at));

  return (
    <Card id="capacity-busiest" title={t('pages.capacity.busiest.title')} sub={t('pages.capacity.busiest.sub')}>
      <div className="stack">
        <StatTiles>
          <MomentTile
            label={t('pages.capacity.busiest.on_record')}
            moment={busiest[0]}
            when={when}
            none={t('pages.capacity.busiest.nothing_played')}
          />
          <MomentTile
            label={t('pages.capacity.busiest.in_days', { count: days })}
            moment={recent}
            when={when}
            none={t('pages.capacity.busiest.nothing_in_days', { count: days })}
          />
        </StatTiles>
        <PlainTable
          rows={busiest}
          rowKey={(moment) => moment.at}
          empty={
            <EmptyState title={t('pages.capacity.busiest.nothing_played')}>
              {t('pages.capacity.busiest.empty_sub')}
            </EmptyState>
          }
          columns={[
            {
              key: 'when',
              header: t('pages.capacity.busiest.when'),
              className: 'nowrap',
              cell: ({ at }) => (
                <time dateTime={new Date(at * 1000).toISOString()} title={when(at)}>{byDay ? dateOnly(at) : dateTime(at)}</time>
              ),
            },
            {
              key: 'streams',
              header: t('pages.capacity.busiest.col_streams'),
              ...NUMBERS,
              cell: (moment) => num(moment.streams),
            },
            {
              key: 'transcodes',
              header: t('pages.capacity.busiest.col_transcoded'),
              ...NUMBERS,
              cell: (moment) => num(moment.transcodes),
            },
            {
              key: 'hardware',
              header: t('pages.capacity.busiest.hardware'),
              headerProps: { title: t('pages.capacity.busiest.hardware_title') },
              ...NUMBERS,
              cell: (moment) => num(moment.hardware),
            },
            {
              key: 'software',
              header: t('pages.capacity.busiest.software'),
              headerProps: { title: t('pages.capacity.busiest.software_title') },
              ...NUMBERS,
              cell: (moment) => num(moment.software),
            },
            {
              key: 'unsaid',
              header: t('pages.capacity.busiest.unsaid'),
              headerProps: { title: t('pages.capacity.busiest.unsaid_title') },
              ...NUMBERS,
              cell: (moment) => num(moment.unsaid),
            },
          ]}
        />
      </div>
    </Card>
  );
}

const NUMBERS = { align: 'right', className: 'mono' } as const;

interface MomentTileProps {
  label: string;
  moment: Moment | null | undefined;
  when: (at: Stamp) => string;
  /** Said when there is no such moment. */
  none: string;
}

function MomentTile({ label, moment, when, none }: MomentTileProps) {
  if (!moment) return <StatTile label={label} value="–" hint={none} />;
  const { at, streams, transcodes } = moment;
  const converted = t('pages.capacity.busiest.transcodes', { count: transcodes });
  const hint = transcodes > 0
    ? t('pages.capacity.busiest.hint_transcodes', { transcodes: converted, when: when(at) })
    : when(at);
  return <StatTile label={label} value={t('pages.capacity.busiest.streams', { count: streams })} hint={hint} />;
}

// ---------------------------------------------------------------- the disks

function Disks({ disks, windowMonths }: { disks: Disk[]; windowMonths: number }) {
  return (
    <Card id="capacity-disks" title={t('pages.capacity.disks.title')} sub={t('pages.capacity.disks.sub', { count: windowMonths })}>
      <div className="stack">
        <div className="stack-sm">
          {disks.map((disk) => (
            <div key={disk.folders.join('|')} className="capacity-disk">
              <p>{diskText(disk, windowMonths)}</p>
              <Facts>
                <Fact wide label={t('pages.capacity.disks.folders')}>{disk.folders.join(', ')}</Fact>
                <Fact mono label={t('pages.capacity.disks.free')}>{bytes(disk.free_bytes)}</Fact>
                {/* A disk too new to have a pace has none to show, not one of nothing. */}
                {!disk.young && <Fact mono label={t('pages.capacity.disks.added_a_month')}>{bytes(disk.added_per_month)}</Fact>}
              </Facts>
            </div>
          ))}
        </div>
        <p className="fui-field__help">{t('pages.capacity.disks.counted_by')}</p>
      </div>
    </Card>
  );
}

function diskText(disk: Disk, windowMonths: number): string {
  const libraries = and(disk.libraries);
  // Each disk's own window: one filled more recently is measured from a month after its first file, and not before.
  const count = disk.window_months ?? windowMonths;
  if (disk.young) return t('pages.capacity.disks.young', { libraries });
  if (disk.added_per_month <= 0) return t('pages.capacity.disks.nothing_added', { libraries, count });
  return t('pages.capacity.disks.grew', {
    libraries,
    added: bytes(disk.added_per_month),
    count,
    left: monthsLeft(disk.months_left ?? 0),
  });
}

/** Jellyfin does not say how much room is left: how fast each library grows is all there is to tell. */
function LibraryGrowth({ growth, windowMonths }: { growth: Growth[]; windowMonths: number }) {
  return (
    <Card
      id="capacity-disks"
      title={t('pages.capacity.disks.title')}
      sub={t('pages.capacity.disks.growth_sub', { count: windowMonths })}
    >
      <p className="fui-field__help">{t('pages.capacity.disks.unreported')}</p>
      <PlainTable
        rows={growth}
        rowKey={(library) => library.library}
        empty={null}
        columns={[
          { key: 'library', header: t('pages.capacity.disks.library'), cell: (library) => library.library },
          {
            key: 'added',
            header: t('pages.capacity.disks.added_in', { count: windowMonths }),
            ...NUMBERS,
            cell: (library) => bytes(library.added_bytes),
          },
          {
            key: 'pace',
            header: t('pages.capacity.disks.a_month'),
            ...NUMBERS,
            cell: (library) => (library.young ? '–' : bytes(library.added_per_month)),
          },
        ]}
      />
    </Card>
  );
}
