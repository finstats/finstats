// What was sent lately, to whom, and what could not be.

import { Status, type StatusProps } from '@/components/ui/badge';
import { PlainTable } from '@/components/ui/data-table';
import { dateTime, relTime } from '@/lib/format';
import { t } from '@/lib/i18n';
import { eventSaid } from './words';

interface Delivery {
  state: string;
  target?: string | null;
  error?: string | null;
}
/** Something that happened, and where it was told. */
export interface SentEvent {
  id: number;
  at: number;
  kind: string;
  label?: string | null;
  title: string;
  body?: string | null;
  /** From before there was anywhere to send it. */
  historic?: boolean;
  deliveries: Delivery[];
}

export function SentTable({ events }: { events: SentEvent[] }) {
  return (
    <PlainTable
      rows={events}
      rowKey={({ id }) => id}
      empty={<p className="fui-field__help">{t('notifications.history_empty')}</p>}
      columns={[
        {
          key: 'when',
          header: t('notifications.col_when'),
          cell: ({ at, kind, label }) => (
            <span className="when-cell">
              <time dateTime={new Date(at * 1000).toISOString()} title={dateTime(at)}>
                {relTime(at)}
              </time>
              <span className="cell-sub">{eventSaid({ key: kind, label: label || kind, what: '' }, 'label')}</span>
            </span>
          ),
        },
        {
          key: 'what',
          header: t('notifications.col_what'),
          cell: ({ title, body }) => (
            <div className="notify-what">
              <span>{title}</span>
              {body && <span className="cell-sub">{body}</span>}
            </div>
          ),
        },
        {
          key: 'sent',
          header: t('notifications.col_sent_to'),
          headerProps: { className: 'notify-sent' },
          className: 'notify-sent',
          cell: (event) => <SentTo {...event} />,
        },
      ]}
    />
  );
}

function SentTo({ historic, deliveries }: SentEvent) {
  if (historic) return <span className="muted">{t('notifications.historic')}</span>;
  if (!deliveries.length) return <span className="muted">{t('notifications.nobody_listening')}</span>;
  return deliveries.map((delivery, i) => <DeliveryLine key={i} {...delivery} />);
}

const STATES: Record<string, { tone: StatusProps['tone']; icon: StatusProps['icon']; label?: string }> = {
  sent: { tone: 'good', icon: 'check', label: t('notifications.state.sent') },
  failed: { tone: 'critical', icon: 'alert', label: t('notifications.state.failed') },
  queued: { tone: 'info', icon: 'clock', label: t('notifications.state.queued') },
};

function DeliveryLine({ state, target, error }: Delivery) {
  const { tone, icon, label } = STATES[state] ?? { ...STATES.queued, label: state };
  return (
    <div className="notify-delivery">
      <Status tone={tone} icon={icon} line>
        {[label, target].filter(Boolean).join(' · ')}
      </Status>
      {error && <span className="cell-sub">{error}</span>}
    </div>
  );
}
