// Settings → Account: who is signed in here, and signing out. Signing out ends this browser's session only; keys and
// other browsers are left as they are.

import { useState } from 'react';
import { Avatar } from '@/components/media';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Icon } from '@/components/ui/icon';
import { api } from '@/lib/api';
import { t } from '@/lib/i18n';
import { navigate } from '@/lib/router';
import { me, resetCaches, state } from '@/lib/state';
import { type SettingsSection, useArrival } from './common';

function AccountSection() {
  const [leaving, setLeaving] = useState(false);
  const [{ id, name, has_image, is_admin }] = useState(me); // signing out forgets who it was before the page is gone
  useArrival();

  async function signOut() {
    setLeaving(true);
    try {
      await api.post('/auth/logout', {}, { quiet401: true });
    } catch {
      /* signing out anyway */
    }
    state.user = null;
    resetCaches();
    navigate('/login');
  }

  return (
    <Card id="account" title={t('settings.sections.account.label')} sub={t('settings.account.card_sub')}>
      <div className="fui-setting-row account-row">
        <div className="account-who">
          <Avatar id={id} name={name} size={36} hasImage={has_image} />
          <div className="me-text">
            <span className="account-name">{name}</span>
            <span className="me-role">
              {is_admin ? t('settings.account.role_admin') : t('settings.account.role_user')}
            </span>
          </div>
        </div>
        <Button id="sign-out" busy={leaving && t('settings.account.signing_out')} onClick={signOut}>
          <Icon name="logout" size={14} />
          {t('auth.sign_out')}
        </Button>
      </div>
    </Card>
  );
}

export const account: SettingsSection = {
  key: 'account',
  label: t('settings.sections.account.label'),
  sub: t('settings.sections.account.sub'),
  group: t('settings.groups.account'),
  icon: 'user',
  visible: () => !!state.user,
  entries: [{ id: 'sign-out', label: t('auth.sign_out'), hint: t('settings.account.sign_out_hint') }],
  Section: AccountSection,
};
