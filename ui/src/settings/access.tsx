// Settings → Access: who can use FinStats and what they can see. Jellyfin administrators only. A row for "Everyone" (what
// anybody may) and one for each user. A switch takes effect at once. What everyone has is shown as on, and locked, on
// each person's row, because what is given to a person only ever adds.

import { Fragment, useEffect, useRef, useState } from 'react';
import { Avatar } from '@/components/media';
import { Card } from '@/components/ui/card';
import { type Column, DataTable } from '@/components/ui/data-table';
import { SkeletonRows } from '@/components/ui/skeleton';
import { Toggle } from '@/components/ui/toggle';
import { cn } from '@/finui/cn';
import { api } from '@/lib/api';
import { DataView, useData } from '@/lib/data';
import { t, tOr } from '@/lib/i18n';
import { isAdmin } from '@/lib/state';
import { Problem, SavedNote, type SettingsSection, useArrival, useInTurn } from './common';

interface Permission {
  key: string;
  label: string;
  description: string;
}
interface Person {
  id: string;
  name: string;
  has_image?: boolean;
  is_admin?: boolean;
  /** Disabled in Jellyfin. */
  is_disabled?: boolean;
  permissions?: string[];
}
interface Access {
  available: Permission[];
  /** What everyone may. */
  defaults: string[];
  users: Person[];
}

/** The row of what everyone may, among the people's ids. */
const EVERYONE = 'all';
const SAVED_FOR_MS = 1800;

/** The server's own words where the catalogue does not know the permission yet. */
const labelOf = ({ key, label }: Permission) => tOr(`settings.access.perm.${key}.label`, label);
const descriptionOf = ({ key, description }: Permission) => tOr(`settings.access.perm.${key}.description`, description);

function AccessSection() {
  const access = useData<Access>((signal) => api.get('/permissions', null, { signal }));
  useArrival(access.data !== undefined);

  return (
    <Card id="access" title={t('settings.sections.access.label')} sub={t('settings.sections.access.sub')}>
      <DataView view={access} skeleton={<SkeletonRows count={3} />}>
        {(data) => <AccessTable access={data} />}
      </DataView>
    </Card>
  );
}

function AccessTable({ access }: { access: Access }) {
  const { available, users } = access;
  const people = users.filter((user) => !user.is_admin);
  const admins = users
    .filter((user) => user.is_admin)
    .map((user) => user.name)
    .join(', ');
  const { granted, notes, error, set } = useGrants(access);

  const permission = (one: Permission): Column<Person> => ({
    key: one.key,
    header: labelOf(one),
    headerProps: { scope: 'col', id: `perm-h-${one.key}`, title: descriptionOf(one) },
    className: 'perm-cell',
    cell: ({ id }) => {
      const inherited = id !== EVERYONE && granted[EVERYONE]!.includes(one.key);
      return (
        <Toggle
          checked={inherited || granted[id]!.includes(one.key)}
          onChange={(on) => set(id, one.key, on)}
          disabled={inherited}
          className={cn(inherited && 'is-inherited')}
          title={inherited ? t('settings.access.inherited') : undefined}
          aria-labelledby={`perm-h-${one.key} perm-r-${id}`}
        />
      );
    },
  });

  return (
    <>
      <p className="fui-field__help perm-intro">
        {admins ? t('settings.access.intro_named', { names: admins }) : t('settings.access.intro')}
      </p>
      <DataTable
        unstyled
        className="perm-table"
        rows={[{ id: EVERYONE, name: t('common.everyone') }, ...people]}
        rowKey={({ id }) => id}
        pinned={({ id }) => id === EVERYONE}
        rowProps={({ id }) => ({ 'data-pin': id === EVERYONE ? '' : undefined })}
        columns={[
          {
            key: 'who',
            header: t('settings.access.who'),
            headerProps: { scope: 'col' },
            rowHeader: true,
            className: 'perm-who',
            cellProps: ({ id }) => ({ id: `perm-r-${id}` }),
            cell: (person) => <Who {...person} />,
          },
          ...available.map(permission),
          {
            key: 'status',
            header: <span className="sr-only">{t('settings.access.status')}</span>,
            sort: false,
            className: 'perm-saved',
            cell: ({ id }) => (
              <SavedNote className="perm-note" busy={notes[id] === 'busy'} saved={notes[id] === 'saved'} />
            ),
          },
        ]}
      />
      <Problem id="perm-err">{error && t('settings.access.couldnt_save', { error })}</Problem>
      <dl className="perm-legend">
        {available.map((one) => (
          <Fragment key={one.key}>
            <dt>{labelOf(one)}</dt>
            <dd>{descriptionOf(one)}</dd>
          </Fragment>
        ))}
      </dl>
    </>
  );
}

function Who({ id, name, has_image, is_disabled }: Person) {
  if (id === EVERYONE) {
    return (
      <>
        <span className="perm-name">{name}</span>
        <span className="perm-sub">{t('settings.access.everyone_sub')}</span>
      </>
    );
  }
  return (
    <>
      <span className="user-cell">
        <Avatar id={id} name={name} size={24} hasImage={has_image} />
        <span className="perm-name">{name}</span>
      </span>
      {is_disabled && <span className="perm-sub">{t('settings.access.disabled')}</span>}
    </>
  );
}

/** Each row's permissions, by whose they are. */
type Grants = Record<string, string[]>;
const grantsOf = ({ defaults, users }: Access): Grants =>
  Object.fromEntries([[EVERYONE, defaults], ...users.map(({ id, permissions }) => [id, permissions ?? []])]);
const changed = (grants: Grants, who: string, permission: string, on: boolean): Grants => {
  const others = grants[who]!.filter((one) => one !== permission);
  return { ...grants, [who]: on ? [...others, permission] : others };
};

/** What everybody has been given. A switch shows at once what was pressed, and goes back if it could not be saved. */
function useGrants(access: Access) {
  const [granted, setGranted] = useState(() => grantsOf(access));
  const [notes, setNotes] = useState<Record<string, 'busy' | 'saved' | null>>({});
  const [error, setError] = useState<string | null>(null);
  const saved = useRef(granted);
  const inTurn = useInTurn();
  // Read again: what stood here from the last visit may be old.
  useEffect(() => {
    setGranted((saved.current = grantsOf(access)));
  }, [access]);
  const note = (who: string, what: 'busy' | 'saved' | null) => setNotes((was) => ({ ...was, [who]: what }));

  function set(who: string, permission: string, on: boolean) {
    setGranted((was) => changed(was, who, permission, on));
    // Each save is built from what the one before it saved.
    void inTurn(async () => {
      setError(null);
      note(who, 'busy');
      const next = changed(saved.current, who, permission, on);
      try {
        await api.put(who === EVERYONE ? '/permissions/defaults' : `/permissions/users/${who}`, {
          permissions: next[who],
        });
        saved.current = next;
        note(who, 'saved');
        setTimeout(() => setNotes((was) => (was[who] === 'saved' ? { ...was, [who]: null } : was)), SAVED_FOR_MS);
      } catch (e) {
        setGranted((was) => changed(was, who, permission, !on));
        note(who, null);
        setError((e as Error).message);
      }
    });
  }
  return { granted, notes, error, set };
}

export const access: SettingsSection = {
  key: 'access',
  label: t('settings.sections.access.label'),
  sub: t('settings.sections.access.sub'),
  icon: 'users',
  visible: () => isAdmin(),
  entries: [{ id: 'access', label: t('settings.access.permissions'), hint: t('settings.access.permissions_hint') }],
  Section: AccessSection,
};
