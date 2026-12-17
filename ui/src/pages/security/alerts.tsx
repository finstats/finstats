// The alerts: what does not add up, and what somebody made of it.

import { Avatar } from '@/components/media';
import { Paged } from '@/components/paged';
import { RelTime } from '@/components/time';
import { Status } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { EmptyChart } from '@/components/ui/empty';
import { Icon } from '@/components/ui/icon';
import { Segmented } from '@/components/ui/segmented';
import type { WorldMapHandle } from '@/components/world-map';
import { WriteButton } from '@/components/write-button';
import { cn } from '@/finui/cn';
import { api } from '@/lib/api';
import { dateTime, relTime } from '@/lib/format';
import { t } from '@/lib/i18n';
import { type Alert, type AlertList, countryOf, journeyOf, type Sighting, travelText } from '@/pages/security/overview';
import { askResolve } from '@/pages/security/resolve';

export const ALERT_STATUSES = ['open', 'resolved', 'all'] as const;
export type AlertStatus = (typeof ALERT_STATUSES)[number];

// A colour always comes with an icon and a word.
const MEDIUM = { tone: 'warning', label: t('pages.security.severity.medium') } as const;
const SEVERITIES: Record<string, { tone: 'critical' | 'warning'; label: string }> = {
  high: { tone: 'critical', label: t('pages.security.severity.high') },
  medium: MEDIUM,
};
const KINDS: Record<string, string> = {
  impossible_travel: t('pages.security.kind.impossible_travel'),
  new_country: t('pages.security.kind.new_country'),
};

interface AlertActions {
  /** Whether they may resolve alerts and open them again. */
  canManage: boolean;
  /** Something was resolved, or opened again. */
  onChanged: () => unknown;
  /** Brings places into view on the map. */
  onShow: WorldMapHandle['show'];
}

export interface AlertsCardProps extends AlertActions {
  alerts: AlertList;
  /** The ones asked for; while they are on their way, the list is still of `listed`. */
  status: AlertStatus;
  listed: AlertStatus;
  onStatus: (status: AlertStatus) => void;
  /** The alerts are those of everybody, not of somebody picked. */
  ofEverybody: boolean;
  onPage: (page: number) => void;
}

export function AlertsCard({ alerts, status, listed, onStatus, ofEverybody, onPage, ...actions }: AlertsCardProps) {
  const { rows, page, per_page: perPage, total, open } = alerts;
  return (
    <Card
      title={t('pages.security.alerts_title')}
      sub={t('pages.security.alerts_sub')}
      actions={
        <>
          {actions.canManage && listed === 'open' && open > 1 && ofEverybody && (
            <WriteButton
              variant="ghost"
              write={() => api.post('/security/alerts/resolve-all')}
              busyLabel={t('pages.security.resolving')}
              onDone={actions.onChanged}
            >
              <Icon name="check" size={13} />
              {t('pages.security.resolve_all')}
            </WriteButton>
          )}
          <Segmented
            size="sm"
            label={t('pages.security.which_alerts')}
            value={status}
            onChange={onStatus}
            options={[
              { value: 'open', label: open ? t('pages.security.tab_open_count', { count: open }) : t('pages.security.tab_open') },
              { value: 'resolved', label: t('pages.security.tab_resolved') },
              { value: 'all', label: t('pages.security.tab_all') },
            ]}
          />
        </>
      }
    >
      <Paged
        shown={rows.length}
        page={page}
        perPage={perPage}
        total={total}
        onPage={onPage}
        empty={
          <EmptyChart small>
            {listed === 'open' ? t('pages.security.alerts_empty_open') : t('pages.security.alerts_empty')}
          </EmptyChart>
        }
      >
        <ul className="alert-list">
          {rows.map((alert) => <AlertRow key={alert.id} alert={alert} {...actions} />)}
        </ul>
      </Paged>
    </Card>
  );
}

function AlertRow({ alert, canManage, onChanged, onShow }: AlertActions & { alert: Alert }) {
  const { tone, label } = SEVERITIES[alert.severity] ?? MEDIUM;
  const journey = journeyOf(alert);
  const { to } = alert.details;
  const onMap = journey ? [journey.from, journey.to] : to && [to];

  return (
    <li className={cn('alert-row', !!alert.resolved_at && 'is-resolved')}>
      <div className="alert-head">
        <Status tone={tone}>{label}</Status>
        <strong className="alert-kind">{KINDS[alert.kind] || alert.kind}</strong>
        <a className="user-cell" href={`/users/${alert.user_id}`}>
          <Avatar id={alert.user_id} name={alert.user_name} size={20} hasImage={alert.has_image} />
          {alert.user_name}
        </a>
        <span className="alert-when"><RelTime at={alert.at} /></span>
      </div>
      <p className="alert-text">{alertText(alert)}</p>
      <div className="alert-sides">
        {journey && <SightingFacts label={t('pages.security.side_before')} seen={journey.from} />}
        {to && <SightingFacts label={journey ? t('pages.security.side_then') : t('pages.security.side_seen')} seen={to} />}
      </div>
      {!!alert.resolved_at && <Resolution alert={alert} />}
      <div className="alert-actions">
        {onMap && (
          <Button size="sm" variant="ghost" onClick={() => onShow(onMap, { line: !!journey })}>
            <Icon name="compass" size={13} />
            {t('pages.security.show_on_map')}
          </Button>
        )}
        {canManage && <ResolveButton alert={alert} onDone={onChanged} />}
      </div>
    </li>
  );
}

function alertText(alert: Alert): string {
  const journey = journeyOf(alert);
  if (journey) {
    return t('pages.security.travel_text', { from: journey.from.place, to: journey.to.place, travel: travelText(journey) });
  }
  const { to, known } = alert.details;
  const country = countryOf(alert.details);
  const first = to?.place
    ? t('pages.security.first_time_place', { country, place: to.place })
    : t('pages.security.first_time', { country });
  return `${first} ${t('pages.security.known_before', { count: known })}`;
}

function SightingFacts({ label, seen }: { label: string; seen: Sighting }) {
  return (
    <div className="alert-side">
      <div className="alert-side-label">{label}</div>
      <div className="alert-side-place">
        <Icon name={seen.home ? 'home' : 'globe'} size={13} />
        {seen.place}
      </div>
      <div className="alert-side-what">{seen.what}</div>
      <div className="alert-side-meta mono">
        <span title={dateTime(seen.at)}>{dateTime(seen.at)}</span>
        {seen.ip && <span>{seen.ip}</span>}
      </div>
    </div>
  );
}

/** Who looked at it, when, and the note they left. */
function Resolution({ alert: { resolved_at, resolved_by, note, muted } }: { alert: Alert }) {
  return (
    <p className="alert-resolved">
      <Icon name="check" size={13} />
      {t('pages.security.resolved_by', { when: relTime(resolved_at), name: resolved_by || t('pages.security.someone') })}
      {note && `: ${note}`}
      {muted && ` · ${t('pages.security.muted')}`}
    </p>
  );
}

function ResolveButton({ alert, onDone }: { alert: Alert; onDone: () => unknown }) {
  if (alert.resolved_at) {
    return (
      <WriteButton
        variant="ghost"
        write={() => api.post(`/security/alerts/${alert.id}/reopen`)}
        busyLabel={t('pages.security.reopening')}
        onDone={onDone}
      >
        <Icon name="refresh" size={13} />
        {t('pages.security.reopen')}
      </WriteButton>
    );
  }
  return (
    <Button size="sm" onClick={() => askResolve(alert, onDone)}>
      <Icon name="check" size={13} />
      {t('pages.security.resolve_more')}
    </Button>
  );
}
