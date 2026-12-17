// Adding a destination, and changing one. Its address is never sent back, so changing it without typing the address again
// keeps the one that is stored; so does its token.

import { type FormEvent, useEffect, useState } from 'react';
import { Button } from '@/components/ui/button';
import { FormField } from '@/components/ui/field';
import { api, type ApiError } from '@/lib/api';
import { t } from '@/lib/i18n';
import { can, isAdmin } from '@/lib/state';
import { Check, Field, Problem, useForm } from '@/settings/common';
import {
  addressHelp,
  type Catalogue,
  type Channel,
  channelName,
  channelSaid,
  type Destination,
  type EventKind,
  eventSaid,
  extraMissing,
  extraSaid,
  fieldOf,
  groupName,
  secretHelp,
  secretMissing,
  severityName,
  topicMissing,
} from './words';

type Scope = Destination['scope'];

interface DestinationFormProps {
  catalogue: Catalogue;
  /** The one being changed. */
  existing?: Destination;
  /** May add one that is the server's, not only their own. */
  canAddServer: boolean;
  onSaved: () => void;
  onCancel: () => void;
}

export function DestinationForm({ catalogue, existing, canAddServer, onSaved, onCancel }: DestinationFormProps) {
  const form = useForm<string>('notify');
  const [channel, setChannel] = useState(
    () => catalogue.channels.find(({ key }) => key === existing?.kind) ?? catalogue.channels[0]!,
  );
  const [scope, setScope] = useState<Scope>(existing?.scope ?? (canAddServer ? 'server' : 'me'));
  const [events, setEvents] = useState(() => existing?.events ?? startingEvents(catalogue));
  const [severity, setSeverity] = useState(existing?.min_severity ?? catalogue.severities[0]);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => form.focus(existing ? 'name' : 'kind'), []);

  const toggle = (key: string, on: boolean) =>
    setEvents((was) => (on ? [...was, key] : was.filter((one) => one !== key)));
  function changeScope(next: Scope) {
    setScope(next);
    // What is somebody's own is never sent to the server's, so it is not left ticked there.
    if (next === 'server')
      setEvents((was) => was.filter((key) => !catalogue.events.some((event) => event.key === key && event.own_only)));
  }

  const { extras = [], needs_topic, fixed_url } = channel;
  function wrong(): Record<string, string> {
    const missing: Record<string, string> = {};
    if (!existing && !fixed_url && !form.text('url'))
      missing.url = t('notifications.enter_address', { example: channel.example });
    if (needs_topic && !existing?.topic_hidden && !form.text('topic')) missing.topic = topicMissing(channel);
    for (const extra of extras)
      if (extra.required && !form.text(nameOf(extra.key))) missing[nameOf(extra.key)] = extraMissing(extra);
    if (channel.secret_required && !existing?.has_secret && !form.value('secret'))
      missing.secret = secretMissing(channel);
    return missing;
  }
  function body() {
    const url = !fixed_url && form.text('url'),
      secret = form.value('secret'),
      topic = needs_topic && form.text('topic');
    return {
      kind: channel.key,
      name: form.text('name'),
      events: catalogue.events.filter(({ key }) => events.includes(key)).map(({ key }) => key),
      with_addresses: can('see_network') ? form.checked('addresses') : !!existing?.with_addresses,
      min_severity: severity,
      accept_invalid_certs: isAdmin() ? form.checked('certs') : !!existing?.accept_invalid_certs,
      enabled: existing ? form.checked('enabled') : true,
      ...(!existing && { scope }),
      ...(url && { url }),
      ...(secret && { secret }),
      ...(topic && { topic }),
      ...(extras.length > 0 && { options: Object.fromEntries(extras.map(({ key }) => [key, form.text(nameOf(key))])) }),
    };
  }

  async function submit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    const missing = wrong();
    form.refuse(missing);
    if (Object.keys(missing).length) return;
    setSaving(true);
    try {
      if (existing) await api.put(`/notifications/targets/${existing.id}`, body());
      else await api.post('/notifications/targets', body());
      onSaved();
    } catch (e) {
      const refusal = e as ApiError,
        text = refusal.message || t('notifications.went_wrong');
      const field = fieldOf(refusal, channel);
      if (field) form.refuse({ [extras.some(({ key }) => key === field) ? nameOf(field) : field]: text });
      else setError(text);
      setSaving(false);
    }
  }

  return (
    <form ref={form.ref} className="conn-form" noValidate onSubmit={submit}>
      <h3 className="conn-form-title">
        {existing ? t('notifications.edit_title', { name: existing.name }) : t('notifications.add_title')}
      </h3>
      <div className="form-grid">
        <Field id="notify-kind" label={t('notifications.kind')} help={channelSaid(channel, 'what')}>
          <select
            className="fui-field__input"
            id="notify-kind"
            aria-describedby="notify-kind-help"
            disabled={!!existing}
            value={channel.key}
            onChange={(e) => setChannel(catalogue.channels.find(({ key }) => key === e.currentTarget.value)!)}
          >
            {catalogue.channels.map(({ key, label }) => (
              <option key={key} value={key}>
                {channelName(key, label)}
              </option>
            ))}
          </select>
        </Field>
        <FormField
          id="notify-name"
          label={t('notifications.name_label')}
          help={t('notifications.name_help')}
          autoComplete="off"
          defaultValue={existing?.name}
        />
        <ChannelFields form={form} channel={channel} existing={existing} />
        {!existing && canAddServer && <ScopeChoice value={scope} onChange={changeScope} />}
        <Field id="notify-sev" label={t('notifications.how_much')}>
          <select
            className="fui-field__input"
            id="notify-sev"
            value={severity}
            onChange={(e) => setSeverity(e.currentTarget.value)}
          >
            {catalogue.severities.map((one) => (
              <option key={one} value={one}>
                {severityName(one)}
              </option>
            ))}
          </select>
        </Field>
      </div>
      <div className="fui-field">
        <span className="fui-field__label">{t('notifications.what_to_send')}</span>
        <div className="notify-events">
          {catalogue.groups.map((group) => (
            <EventGroup
              key={group.key}
              title={groupName(group)}
              events={catalogue.events.filter((event) => event.group === group.key)}
              scope={scope}
              ticked={events}
              onToggle={toggle}
            />
          ))}
        </div>
      </div>
      <div className="fui-field">
        {/* Addresses reach a personal destination only with see_network, as they do on every page. */}
        {can('see_network') && (
          <Check
            id="notify-addresses"
            help={t('notifications.with_addresses_help')}
            defaultChecked={existing?.with_addresses}
          >
            {t('notifications.with_addresses')}
          </Check>
        )}
        {isAdmin() && (
          <Check
            id="notify-certs"
            help={t('notifications.self_signed_help')}
            defaultChecked={existing?.accept_invalid_certs}
          >
            {t('notifications.self_signed')}
          </Check>
        )}
        {existing && (
          <Check id="notify-enabled" defaultChecked={existing.enabled}>
            {t('notifications.switched_on')}
          </Check>
        )}
      </div>
      <Problem id="notify-form-err">{error}</Problem>
      <div className="form-actions">
        <Button variant="primary" type="submit" busy={saving && t('notifications.saving')}>
          {existing ? t('common.save') : t('notifications.add_destination')}
        </Button>
        <Button variant="ghost" onClick={onCancel}>
          {t('common.cancel')}
        </Button>
      </div>
    </form>
  );
}

/** An extra's field in the form: `notify-x-from`. */
const nameOf = (extra: string) => `x-${extra}`;

/** The chatty kinds start unticked, and so does what is only ever somebody's own. */
const startingEvents = ({ events }: Catalogue) =>
  events.filter(({ group, own_only }) => group !== 'playback' && !own_only).map(({ key }) => key);

interface ChannelFieldsProps {
  form: ReturnType<typeof useForm<string>>;
  channel: Channel;
  existing?: Destination;
}

/** What this kind of destination needs to be reached: its address, the one field beside it, its own extras, a token. */
function ChannelFields({ form, channel, existing }: ChannelFieldsProps) {
  const { fixed_url, example, needs_topic, topic_example, extras = [], secret_label } = channel;
  const unchanged = t('notifications.unchanged');
  const secretNotes = [existing?.has_secret && t('notifications.keep_secret'), secretHelp(channel)];

  return (
    <>
      {!fixed_url && (
        <FormField
          {...form.field('url')}
          label={t('notifications.address')}
          help={addressHelp(channel)}
          inputMode="url"
          autoComplete="off"
          placeholder={existing ? unchanged : example}
        />
      )}
      {needs_topic && (
        <FormField
          {...form.field('topic')}
          label={channelSaid(channel, 'topic_label')}
          help={channelSaid(channel, 'topic_help')}
          autoComplete="off"
          // Somebody else's topic is not shown, not even to an administrator: it stays as it is unless typed again.
          placeholder={existing?.topic_hidden ? unchanged : topic_example}
          defaultValue={existing?.topic ?? ''}
        />
      )}
      {extras.map((extra) => (
        <FormField
          key={extra.key}
          {...form.field(nameOf(extra.key))}
          label={extraSaid(extra, 'label')}
          help={extraSaid(extra, 'help')}
          autoComplete="off"
          placeholder={extra.example}
          defaultValue={existing?.options?.[extra.key] ?? ''}
        />
      ))}
      {secret_label && (
        <FormField
          {...form.field('secret')}
          label={channelSaid(channel, 'secret_label')}
          help={secretNotes.filter(Boolean).join(' ')}
          type="password"
          autoComplete="new-password"
          placeholder={existing?.has_secret ? unchanged : ''}
        />
      )}
    </>
  );
}

function ScopeChoice({ value, onChange }: { value: Scope; onChange: (scope: Scope) => void }) {
  const radio = (scope: Scope) => ({
    type: 'radio',
    name: 'notify-scope',
    id: `notify-scope-${scope}`,
    checked: value === scope,
    onChange: () => onChange(scope),
  });
  return (
    <div className="fui-field">
      <span className="fui-field__label">{t('notifications.who_for')}</span>
      <label className="fui-field__check">
        <input {...radio('server')} />
        {t('notifications.scope_server')}
      </label>
      <label className="fui-field__check">
        <input {...radio('me')} />
        {t('notifications.scope_me')}
      </label>
    </div>
  );
}

interface EventGroupProps {
  title: string;
  events: EventKind[];
  /** Whose the destination is: what is somebody's own is offered only to a destination of one's own. */
  scope: Scope;
  ticked: string[];
  onToggle: (key: string, on: boolean) => void;
}

function EventGroup({ title, events, scope, ticked, onToggle }: EventGroupProps) {
  if (!events.length) return null;
  return (
    <div className="notify-group">
      <h4 className="section-label">{title}</h4>
      {events.map((event) => (
        <label key={event.key} className="fui-field__check notify-event" hidden={event.own_only && scope !== 'me'}>
          <input
            type="checkbox"
            id={`notify-ev-${event.key}`}
            checked={ticked.includes(event.key)}
            onChange={(e) => onToggle(event.key, e.currentTarget.checked)}
          />
          <span>
            <span className="notify-event-label">{eventSaid(event, 'label')}</span>
            <span className="fui-field__help">{eventSaid(event, 'what')}</span>
          </span>
        </label>
      ))}
    </div>
  );
}
