// Settings → Home network: which plays count as local and which as remote. Private addresses are local by nature. The
// household's own public address is local too (a phone on the Wi-Fi reaching Jellyfin through its public name arrives
// with it), and FinStats has to learn that one.

import { type FormEvent, useRef } from 'react';
import { Button } from '@/components/ui/button';
import { SettingRow } from '@/components/ui/setting-row';
import { api } from '@/lib/api';
import { dateTime, relTime } from '@/lib/format';
import { lang, t, tNode } from '@/lib/i18n';
import { can } from '@/lib/state';
import {
  couldntSave,
  FormActions,
  Problem,
  SettingsCard,
  type SettingsSection,
  SwitchRow,
  useSave,
  useSettings,
} from './common';

interface KnownAddress {
  ip: string;
  source: string;
  last_seen: number;
}

function NetworkSection() {
  const settings = useSettings();

  return (
    <SettingsCard
      view={settings}
      id="network"
      title={t('settings.sections.network.label')}
      sub={t('settings.network.card_sub')}
      bodyClass="fui-setting-row__rows"
    >
      {(now) => (
        <>
          <SwitchRow
            id="public_ip_lookup"
            label={t('settings.network.lookup')}
            help={t('settings.network.lookup_help')}
            checked={!!now.public_ip_lookup}
            onSave={(on) => settings.save({ public_ip_lookup: on })}
          />
          {/* The household's addresses are network details, and calling one home decides which alerts are raised. */}
          {can('see_network') && (
            <SettingRow id="known-home" label={t('settings.network.known')} help={t('settings.network.known_help')}>
              <KnownHome
                addresses={now.known_home_addresses ?? []}
                lookup={now.public_ip_lookup}
                onLearned={settings.show}
              />
            </SettingRow>
          )}
          {can('see_network') && can('see_everyone') && (
            <HomeForm addresses={now.home_addresses ?? []} onSave={settings.save} />
          )}
          <p className="fui-field__help fui-setting-row__foot">{services(now.public_ip_services ?? [])}</p>
        </>
      )}
    </SettingsCard>
  );
}

/** Who is asked for the household's address. */
function services(addresses: string[]): string {
  if (!addresses.length) return t('settings.network.foot_none');
  const names = addresses.map((address) => address.replace(/^https?:\/\//, ''));
  return t('settings.network.foot', { services: new Intl.ListFormat(lang(), { type: 'disjunction' }).format(names) });
}

interface KnownHomeProps {
  addresses: KnownAddress[];
  /** FinStats may ask for the address. */
  lookup: boolean;
  onLearned: (settings: any) => void;
}

function KnownHome({ addresses, lookup, onLearned }: KnownHomeProps) {
  const asking = useSave();
  // The only thing that ever asks again, because a person pressed it.
  const ask = () => asking.run(async () => onLearned(await api.post('/settings/public-ip')));

  return (
    <div className="home-known">
      {addresses.length ? (
        <ul className="home-ips">
          {addresses.map(({ ip, source, last_seen }) => (
            <li key={ip}>
              <span className="mono">{ip}</span>
              <span className="muted">
                {source === 'manual'
                  ? t('settings.network.added_by_you')
                  : tNode('settings.network.found', {
                      when: <span title={dateTime(last_seen)}>{relTime(last_seen)}</span>,
                    })}
              </span>
            </li>
          ))}
        </ul>
      ) : (
        <p className="fui-field__help">{lookup ? t('settings.network.none_yet') : t('settings.network.none')}</p>
      )}
      {lookup && (
        <div className="form-actions">
          <Button size="sm" busy={asking.busy && t('settings.network.asking')} onClick={ask}>
            {t('settings.network.look_up')}
          </Button>
        </div>
      )}
      <Problem id="lookup-err">
        {asking.error && t('settings.network.lookup_failed', { error: asking.error.message })}
      </Problem>
    </div>
  );
}

interface HomeFormProps {
  addresses: string[];
  onSave: (patch: { home_addresses: string[] }) => Promise<unknown>;
}

/** Addresses that are home too, one a line, or however they are separated. */
function HomeForm({ addresses, onSave }: HomeFormProps) {
  const input = useRef<HTMLTextAreaElement>(null);
  const saving = useSave();

  async function submit(e: FormEvent) {
    e.preventDefault();
    const typed = input.current!.value.split(/[\s,;]+/).filter(Boolean);
    if (await saving.run(() => onSave({ home_addresses: typed }))) input.current!.value = typed.join('\n');
  }

  return (
    <form className="fui-setting-row__rows" noValidate onSubmit={submit}>
      <SettingRow
        id="home_addresses"
        label={t('settings.network.other')}
        labelFor="f-home"
        help={t('settings.network.other_help')}
        error={<Problem id="home-err">{couldntSave(saving.error)}</Problem>}
      >
        <textarea
          ref={input}
          className="fui-field__input home-input mono"
          id="f-home"
          rows={2}
          spellCheck="false"
          autoComplete="off"
          placeholder="203.0.113.7"
          aria-invalid={saving.error ? true : undefined}
          aria-describedby="home_addresses-help"
          defaultValue={addresses.join('\n')}
        />
      </SettingRow>
      <FormActions busy={saving.busy} saved={saving.saved}>
        {t('settings.network.save')}
      </FormActions>
    </form>
  );
}

export const network: SettingsSection = {
  key: 'network',
  label: t('settings.sections.network.label'),
  sub: t('settings.sections.network.sub'),
  group: t('settings.groups.tracking'),
  icon: 'lan',
  visible: () => can('manage'),
  entries: [
    { id: 'public_ip_lookup', label: t('settings.network.lookup'), hint: t('settings.network.lookup_hint') },
    { id: 'known-home', label: t('settings.network.known'), hint: t('settings.network.known_hint') },
    { id: 'home_addresses', label: t('settings.network.other'), hint: t('settings.network.other_hint') },
  ],
  Section: NetworkSection,
};
