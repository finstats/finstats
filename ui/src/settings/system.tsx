// Settings → System: everywhere FinStats can reach, what it holds, and what it is built on. Its jobs have a section of
// their own (Tasks). Nothing here is a setting; it is the machine showing its work.

import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Fact, Facts } from '@/components/ui/facts';
import { Icon } from '@/components/ui/icon';
import { SkeletonRows } from '@/components/ui/skeleton';
import { cn } from '@/finui/cn';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { bytes, dateTime, num, relTime } from '@/lib/format';
import { t, tNode } from '@/lib/i18n';
import { can, isAdmin } from '@/lib/state';
import { type SettingsSection, useArrival, useTasks } from './common';

const STATES: Record<string, { label: string; className?: string }> = {
  always: { label: t('settings.system.state.always'), className: 'is-always' },
  on: { label: t('settings.system.state.on'), className: 'is-on' },
  off: { label: t('settings.system.state.off') },
};

function SystemSection() {
  const tasks = useTasks();
  useArrival(tasks.data !== undefined);

  return (
    <>
      {isAdmin() && <OutboundCard />}
      <Card id="database" title={t('settings.system.database')}>
        <DataView view={tasks} skeleton={<SkeletonRows count={1} />}>
          {({ db }) =>
            db && (
              <Facts>
                <Fact label={t('settings.system.size_on_disk')} mono>
                  {bytes(db.size_bytes)}
                </Fact>
                <Fact label={t('settings.system.plays')} mono>
                  {num(db.plays)}
                </Fact>
                <Fact label={t('settings.system.library_items')} mono>
                  {num(db.items)}
                </Fact>
                <Fact label={t('settings.system.oldest_play')} mono>
                  {dateTime(db.oldest_play_at)}
                </Fact>
              </Facts>
            )
          }
        </DataView>
      </Card>
      {/* FinStats' own licence and every third-party one, on their own page: half a megabyte of text belongs where
          somebody goes looking for it. */}
      <Card id="licences" title={t('settings.system.licences')} sub={t('settings.system.licences_sub')}>
        <Button href="/licenses">
          <Icon name="log" size={14} />
          {t('settings.system.third_party')}
          <Icon name="chevronRight" size={14} />
        </Button>
      </Card>
      <Card id="components" title={t('settings.system.components')} sub={t('settings.system.components_sub')}>
        <Button href="https://finui.finstats.no/" target="_blank" rel="noopener noreferrer">
          <Icon name="layers" size={14} />
          FinUI
          <Icon name="external" size={14} />
        </Button>
      </Card>
    </>
  );
}

/** Somewhere FinStats can reach. */
interface Destination {
  what: string;
  state: string;
  hosts?: string[];
  why: string;
  last_at?: number | null;
  error?: string | null;
}

/** The privacy promise in the README, assembled from what the running program knows. Nothing is recorded for this list:
 *  every line is read from something FinStats already kept. */
function OutboundCard() {
  const outbound = useData<{ destinations: Destination[]; total: number; reachable: number }>((signal) =>
    api.get('/outbound', null, { signal }),
  );

  return (
    <Card id="outbound" title={t('settings.system.outbound')} sub={t('settings.system.outbound_sub')}>
      <DataView view={outbound} className="net-stack" skeleton={<SkeletonRows count={3} />}>
        {({ destinations, total, reachable }) => {
          const off = total - reachable;
          const count = { on: reachable, total, off };
          return (
            <>
              {destinations.map((destination) => (
                <OutboundRow key={destination.what} {...destination} />
              ))}
              <p className="fui-field__help">
                {off ? t('settings.system.reach_some_off', count) : t('settings.system.reach_all', count)}{' '}
                {t('settings.system.promise')}
              </p>
            </>
          );
        }}
      </DataView>
    </Card>
  );
}

function OutboundRow({ what, state, hosts, why, last_at, error }: Destination) {
  const { label, className } = STATES[state] ?? STATES.off!;
  return (
    <div className="out-row">
      <div className="out-head">
        <span className="out-what">{what}</span>
        <span className={cn('out-state', className)}>{label}</span>
      </div>
      {!!hosts?.length && <div className="out-hosts mono">{hosts.join(', ')}</div>}
      <p className="fui-field__help">{why}</p>
      {!!last_at && (
        <p className="fui-field__help">
          {tNode('settings.system.last_answered', { when: <span title={dateTime(last_at)}>{relTime(last_at)}</span> })}
        </p>
      )}
      {error && <p className="fui-field__help">{t('settings.system.last_failed', { error })}</p>}
    </div>
  );
}

export const system: SettingsSection = {
  key: 'system',
  label: t('settings.sections.system.label'),
  sub: t('settings.sections.system.sub'),
  group: t('settings.groups.data'),
  icon: 'cpu',
  visible: () => can('manage'),
  entries: [
    { id: 'outbound', label: t('settings.system.outbound'), hint: t('settings.system.outbound_hint') },
    { id: 'database', label: t('settings.system.database'), hint: t('settings.system.database_hint') },
    { id: 'licences', label: t('settings.system.licences'), hint: t('settings.system.licences_hint') },
    { id: 'components', label: t('settings.system.gallery'), hint: t('settings.system.gallery_hint') },
  ],
  Section: SystemSection,
};
