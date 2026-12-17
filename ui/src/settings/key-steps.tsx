// Making a key and changing one, in the shape of Cloudflare's API tokens: a template or nothing, the form, and what it
// comes to in plain words before it is made. Each step has an address (`/settings/keys/new`, `…/new?template=dashboard`,
// `…?step=summary`, and `/settings/keys/:id` for a key there is), so Back goes a step back with everything as it was left.

import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Callout } from '@/components/ui/callout';
import { Card } from '@/components/ui/card';
import { EmptyState } from '@/components/ui/empty';
import { Icon } from '@/components/ui/icon';
import { api, type ApiError } from '@/lib/api';
import { t } from '@/lib/i18n';
import { navigate, type PageProps } from '@/lib/router';
import { Problem } from './common';
import { ask, openExport, openImport, saveAsTemplate } from './key-dialogs';
import {
  bodyOf,
  bringIn,
  change,
  chooseTemplate,
  type Draft,
  forgetDraft,
  hasImport,
  isFillingIn,
  openChange,
  openDraft,
  useDraft,
} from './key-draft';
import { KeyForm } from './key-form';
import {
  type ApiKey,
  type Catalogue,
  type FreshKey,
  fromWhere,
  isCalendarAlone,
  type KeyBody,
  opensShort,
  type SavedTemplate,
  troubles,
  whenWorks,
  whose,
} from './key-words';

export const LIST = '/settings/keys';
export const NEW = `${LIST}/new`;
const templateUrl = (key: string) => `${NEW}?template=${encodeURIComponent(key)}`;
const formUrl = ({ was, template }: Draft) => (was ? `${LIST}/${was.id}` : templateUrl(template ?? 'none'));
const summaryUrl = ({ was }: Draft) => `${was ? `${LIST}/${was.id}` : NEW}?step=summary`;

interface KeyStepsProps {
  id: string;
  query: PageProps['query'];
  catalogue: Catalogue;
  keys: ApiKey[];
  /** The most keys one may have, for who has them all. */
  full: string | null;
  onMade: (key: FreshKey) => void;
  onChanged: (key: ApiKey) => void;
  onRevoke: (key: ApiKey) => void;
  /** Reads the templates again. */
  reload: () => Promise<void>;
}

type Place =
  | { step: 'start' | 'form' | 'summary' }
  | { step: 'theirs'; key: ApiKey }
  | { step: 'gone' }
  | { step: 'elsewhere'; to: string };

/** The step an address names, with the draft it is about ready. One that only makes sense with something filled in, when
 *  nothing is (a reload, a bookmark), leads to where that begins. */
function placeOf({ id, query, catalogue, keys }: KeyStepsProps): Place {
  const summary = query.get('step') === 'summary';
  if (id === 'new') {
    const template = query.get('template');
    if (summary) return isFillingIn() ? { step: 'summary' } : { step: 'elsewhere', to: NEW };
    if (!template) return { step: 'start' };
    if (template === 'import' && !hasImport()) return { step: 'elsewhere', to: NEW };
    openDraft(catalogue, template);
    return { step: 'form' };
  }
  const key = keys.find((one) => String(one.id) === id);
  if (!key) return { step: 'gone' };
  if (!key.mine) return { step: 'theirs', key };
  const underWay = openChange(catalogue, key);
  if (!summary) return { step: 'form' };
  return underWay ? { step: 'summary' } : { step: 'elsewhere', to: `${LIST}/${key.id}` };
}

export function KeySteps(props: KeyStepsProps) {
  const [place] = useState(() => placeOf(props));
  const { catalogue, full, onMade, onChanged, onRevoke, reload } = props;
  useLayoutEffect(() => {
    if (place.step === 'elsewhere') navigate(place.to, { replace: true });
  }, []);

  switch (place.step) {
    case 'start':
      return <Start catalogue={catalogue} full={full} reload={reload} />;
    case 'form':
      return <Form catalogue={catalogue} />;
    case 'summary':
      return <Summary catalogue={catalogue} onMade={onMade} onChanged={onChanged} />;
    case 'theirs':
      return <Theirs catalogue={catalogue} apiKey={place.key} onRevoke={onRevoke} />;
    case 'gone':
      return (
        <Stage>
          <EmptyState title={t('settings.keys.gone')}>{t('settings.keys.gone_why')}</EmptyState>
        </Stage>
      );
    default:
      return null;
  }
}

/** A step drawn: the way back to the list, and the step itself, whose heading gets the focus. */
function Stage({ title, sub, children }: { title?: string; sub?: string | null; children: ReactNode }) {
  return (
    <>
      <a className="back-link" href={LIST}>
        <Icon name="chevronLeft" size={14} />
        {t('settings.keys.all')}
      </a>
      <Card className="key-stage" title={title && <FocusedHeading>{title}</FocusedHeading>} sub={sub}>
        {children}
      </Card>
    </>
  );
}

/** A card's heading that has the focus as it appears: what was pressed to come here is gone. */
export function FocusedHeading({ children }: { children: ReactNode }) {
  const heading = useRef<HTMLSpanElement>(null);
  useEffect(() => heading.current?.focus({ preventScroll: true }), []);
  return (
    <span ref={heading} tabIndex={-1}>
      {children}
    </span>
  );
}

// ---------------------------------------------------------------- 1: what to start from

function Start({ catalogue, full, reload }: Pick<KeyStepsProps, 'catalogue' | 'full' | 'reload'>) {
  const use = t('settings.keys.start.use');
  const fillIn = () =>
    openImport((definition) => {
      bringIn(definition);
      navigate(templateUrl('import'));
    });

  return (
    <Stage title={t('settings.keys.start.title')} sub={t('settings.keys.start.sub')}>
      {full && <Callout tone="warning">{t('settings.keys.full', { max: full })}</Callout>}
      <h3 className="section-label">{t('settings.keys.start.templates')}</h3>
      <ul className="key-templates">
        {catalogue.templates.map(({ key, label, what }) => (
          <TemplateRow key={key} id={key} label={label} what={what}>
            <UseTemplate catalogue={catalogue} template={key}>
              {use}
            </UseTemplate>
          </TemplateRow>
        ))}
      </ul>
      {catalogue.saved.length > 0 && (
        <>
          <h3 className="section-label">{t('settings.keys.start.saved')}</h3>
          <ul className="key-templates" id="key-templates-saved">
            {catalogue.saved.map((template) => (
              <OwnTemplate key={template.id} catalogue={catalogue} template={template} reload={reload} />
            ))}
          </ul>
        </>
      )}
      <h3 className="section-label">{t('settings.keys.start.custom')}</h3>
      <ul className="key-templates">
        <TemplateRow id="none" label={t('settings.keys.start.none')} what={t('settings.keys.start.none_what')}>
          <UseTemplate catalogue={catalogue} template="none">
            {t('settings.keys.start.begin')}
          </UseTemplate>
        </TemplateRow>
        <TemplateRow id="import" label={t('settings.keys.start.import')} what={t('settings.keys.start.import_what')}>
          <Button size="sm" id="key-import" onClick={fillIn}>
            {t('settings.keys.start.import_do')}
          </Button>
        </TemplateRow>
      </ul>
    </Stage>
  );
}

interface TemplateRowProps {
  id: string;
  label: string;
  what: string;
  children: ReactNode;
}
const TemplateRow = ({ id, label, what, children }: TemplateRowProps) => (
  <li className="key-template" data-row={id}>
    <div className="key-template__text">
      <span className="key-template__name" id={`key-template-${id}`}>
        {label}
      </span>
      <span className="key-template__what">{what}</span>
    </div>
    {children}
  </li>
);

const UseTemplate = ({
  catalogue,
  template,
  children,
}: {
  catalogue: Catalogue;
  template: string;
  children: string;
}) => (
  <Button
    size="sm"
    href={templateUrl(template)}
    id={`key-template-${template}-use`}
    aria-labelledby={`key-template-${template}-use key-template-${template}`}
    data-template={template}
    onClick={() => chooseTemplate(catalogue, template)}
  >
    {children}
  </Button>
);

interface OwnTemplateProps {
  catalogue: Catalogue;
  template: SavedTemplate;
  reload: () => Promise<void>;
}

function OwnTemplate({ catalogue, template, reload }: OwnTemplateProps) {
  const { id, name } = template;
  const { permissions } = catalogue.fit(template);
  const remove = () =>
    ask({
      title: t('settings.keys.template.remove_title', { name }),
      text: t('settings.keys.template.remove_text'),
      yes: t('settings.keys.template.remove_yes'),
      doing: t('settings.keys.template.removing'),
      danger: true,
      act: async () => {
        await api.del(`/keys/templates/${id}`);
        await reload();
      },
    });

  return (
    <TemplateRow
      id={`saved-${id}`}
      label={name}
      what={permissions.length ? opensShort(catalogue, permissions) : t('settings.keys.template.nothing')}
    >
      <Button
        variant="icon"
        className="key-row__remove"
        aria-label={t('settings.keys.template.remove', { name })}
        title={t('settings.keys.row.remove')}
        onClick={remove}
      >
        <Icon name="trash" size={14} />
      </Button>
      <UseTemplate catalogue={catalogue} template={`saved-${id}`}>
        {t('settings.keys.start.use')}
      </UseTemplate>
    </TemplateRow>
  );
}

// ---------------------------------------------------------------- 2: the form

function Form({ catalogue }: { catalogue: Catalogue }) {
  const draft = useDraft();
  const { was } = draft;
  return (
    <Stage
      title={was ? t('settings.keys.form.edit_title', { name: was.name }) : t('settings.keys.form.title')}
      sub={filledInFrom(catalogue, draft)}
    >
      <KeyForm catalogue={catalogue} draft={draft} list={LIST} onDone={() => navigate(summaryUrl(draft))} />
    </Stage>
  );
}

function filledInFrom(catalogue: Catalogue, { was, template, from }: Draft): string | null {
  if (was) return t('settings.keys.form.edit_sub');
  const name = from ?? catalogue.templates.find(({ key }) => key === template)?.label;
  if (name) return t('settings.keys.form.from_template', { name });
  return template === 'import' ? t('settings.keys.import.filled') : null;
}

// ---------------------------------------------------------------- 3: what it comes to

/** Everything a key is, in plain words: a table of its permissions with what each opens, then whose data, from where, and
 *  when it works. `was`: the key as it is now, so what changes is marked. */
function KeyInFull({
  catalogue,
  definition,
  was,
}: {
  catalogue: Catalogue;
  definition: KeyBody & Partial<ApiKey>;
  was?: ApiKey | null;
}) {
  const now = definition.permissions,
    before = was?.permissions ?? [];
  const mark = (words: string) => !!was && <Badge className="key-new">{words}</Badge>;
  const lines = [
    { about: t('settings.keys.about.whose'), says: whose(definition), changed: definition.people !== was?.people },
    {
      about: t('settings.keys.about.from'),
      ...compared(definition, was, (one) => fromWhere(one) ?? t('settings.keys.from.anywhere')),
    },
    { about: t('settings.keys.about.when'), ...compared(definition, was, whenWorks) },
  ];

  return (
    <div className="key-full">
      {/* In the order of the selector, as the form has them: not a list to sort. */}
      <table className="key-table">
        <thead>
          <tr>
            <th scope="col" data-nosort="">
              {t('settings.keys.row.permission')}
            </th>
            <th scope="col" data-nosort="">
              {t('settings.keys.about.opens')}
            </th>
          </tr>
        </thead>
        <tbody>
          {catalogue.sort(new Set(now)).map((permission) => (
            <tr key={permission}>
              <th scope="row" className="key-full__name">
                {catalogue.said(permission)}
                {!before.includes(permission) && mark(t('settings.keys.summary.added'))}
              </th>
              <td className="key-full__what">
                {catalogue.opens(permission).map((what) => (
                  <span key={what}>{what}</span>
                ))}
              </td>
            </tr>
          ))}
          {catalogue.sort(before.filter((permission) => !now.includes(permission))).map((permission) => (
            <tr key={permission} className="is-gone">
              <th scope="row" className="key-full__name">
                {catalogue.said(permission)}
                {mark(t('settings.keys.summary.removed'))}
              </th>
              <td className="key-full__what" />
            </tr>
          ))}
        </tbody>
      </table>
      <dl className="key-lines">
        {lines.map(({ about, says, changed }) => (
          <div key={about} className="key-line-item">
            <dt>{about}</dt>
            <dd>
              {says}
              {changed && mark(t('settings.keys.summary.changed'))}
            </dd>
          </div>
        ))}
      </dl>
    </div>
  );
}

/** What a key says of itself, and whether that is another thing than before. */
const compared = (now: KeyBody, was: ApiKey | null | undefined, say: (key: KeyBody) => string) => ({
  says: say(now),
  changed: !!was && say(now) !== say(was),
});

function Summary({ catalogue, onMade, onChanged }: Pick<KeyStepsProps, 'catalogue' | 'onMade' | 'onChanged'>) {
  const [draft] = useState(useDraft()); // as it was looked over: once saved it is forgotten, before this is gone
  const { was } = draft;
  const body = bodyOf(draft);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [kept, setKept] = useState<string | null>(null);

  async function save() {
    setError(null);
    setSaving(true);
    try {
      if (was) onChanged(await api.put(`/keys/${was.id}`, body));
      else onMade(await api.post('/keys', body));
      forgetDraft();
      navigate(LIST, { replace: true });
    } catch (e) {
      const { field, message } = e as ApiError;
      setSaving(false);
      if (!field) return setError(message);
      // An error about a field is said at the field: the form is a step back, as it was left.
      change({ refusal: { field, message } });
      navigate(formUrl(draft), { replace: true });
    }
  }

  return (
    <Stage title={body.name} sub={was ? t('settings.keys.summary.edit_sub') : t('settings.keys.summary.sub')}>
      <KeyInFull catalogue={catalogue} definition={body} was={was} />
      {isCalendarAlone(body.permissions) && !was && <Callout tone="info">{t('settings.keys.calendar_alone')}</Callout>}
      <p className="fui-field__help">{t('settings.keys.summary.never_more')}</p>
      <Problem id="key-err">{error}</Problem>
      <div className="form-actions key-form__end">
        <Button
          variant="primary"
          busy={saving && (was ? t('settings.common.saving') : t('settings.keys.making'))}
          onClick={save}
        >
          <Icon name={was ? 'check' : 'key'} size={14} />
          {was ? t('settings.keys.summary.save') : t('settings.keys.summary.make')}
        </Button>
        <Button variant="ghost" href={formUrl(draft)}>
          {t('settings.keys.summary.back')}
        </Button>
        <span className="key-form__more">
          <Button size="sm" onClick={() => openExport(body)}>
            {t('settings.keys.export.button')}
          </Button>
          <Button size="sm" onClick={() => saveAsTemplate(body, ({ name }) => setKept(name))}>
            {t('settings.keys.template.save_menu')}
          </Button>
        </span>
      </div>
      <p className="key-note" role="status">
        {kept && (
          <>
            <Icon name="check" size={14} />
            {t('settings.keys.template.saved', { name: kept })}
          </>
        )}
      </p>
    </Stage>
  );
}

// ---------------------------------------------------------------- somebody else's key, to an administrator

function Theirs({
  catalogue,
  apiKey,
  onRevoke,
}: {
  catalogue: Catalogue;
  apiKey: ApiKey;
  onRevoke: (key: ApiKey) => void;
}) {
  return (
    <Stage title={apiKey.name} sub={t('settings.keys.theirs_sub', { name: apiKey.user_name })}>
      {troubles(catalogue, apiKey).map(({ tone, label, why }) => (
        <Callout key={label} tone={tone === 'critical' ? 'warning' : tone} title={label}>
          {why}
        </Callout>
      ))}
      <KeyInFull catalogue={catalogue} definition={apiKey} />
      <div className="form-actions key-form__end">
        <Button tone="danger" onClick={() => onRevoke(apiKey)}>
          {t('settings.keys.revoke_ask')}
        </Button>
      </div>
    </Stage>
  );
}
