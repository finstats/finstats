// Filling in a key: what it opens, as rows of an area, a permission in it and how far it goes; whose data; addresses by
// operator; and the days it works. Everything typed goes into the draft (key-draft.ts), which also says what may be
// chosen and what is wrong. What the server refused is said here too, at the field it is about.

import {
  type FormEvent,
  type ReactNode,
  type SelectHTMLAttributes,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react';
import { Button } from '@/components/ui/button';
import { Callout } from '@/components/ui/callout';
import { ChipChoice } from '@/components/ui/chip';
import { DatePicker, type DatePickerProps } from '@/components/ui/date-picker';
import { FormField, InlineError } from '@/components/ui/field';
import { Icon } from '@/components/ui/icon';
import { cn } from '@/finui/cn';
import { calendarDate, dateFormatChoice, parseDay } from '@/lib/format';
import { t } from '@/lib/i18n';
import { Problem } from './common';
import {
  addAddress,
  addRow,
  type Address,
  areaOf,
  change,
  check,
  type Checked,
  dayAsWritten,
  type Draft,
  type Faults,
  ids,
  isHeld,
  type Length,
  LENGTHS,
  nameOf,
  needsEveryone,
  offered,
  type Operator,
  permissionOf,
  placeRefusal,
  removeAddress,
  removeRow,
  type Row,
  setAddress,
  setEndDay,
  setLength,
  setRow,
  withArea,
  withGroup,
} from './key-draft';
import { type Catalogue, type Group, isCalendarAlone, type Level, levelWord, type People } from './key-words';

interface KeyFormProps {
  catalogue: Catalogue;
  draft: Draft;
  /** Where Cancel goes. */
  list: string;
  /** Nothing is wrong that this page can tell. */
  onDone: () => void;
}

export function KeyForm({ catalogue, draft, list, onDone }: KeyFormProps) {
  const form = useRef<HTMLFormElement>(null);
  const [faults, setFaults] = useState<Faults>({});
  const [said, setSaid] = useState(''); // what changed somewhere else than under the finger
  const focusNext = useFocusNext(form);
  const { was, name, note, people } = draft;
  const locked = !!was && isCalendarAlone(was.permissions);

  function say({ faults, focus }: Checked) {
    setFaults(faults);
    if (focus) focusNext(focus);
  }
  /** Mended: what was said about it goes. */
  const mended = (...fields: (keyof Faults)[]) =>
    setFaults((was) => ({ ...was, ...Object.fromEntries(fields.map((field) => [field, undefined])) }));

  useEffect(() => {
    if (!draft.refusal) return;
    say(placeRefusal(draft, draft.refusal));
    change({ refusal: null });
  }, []);

  function submit(e: FormEvent) {
    e.preventDefault();
    const checked = check(catalogue, draft);
    // A day typed that is none is said by its field, and is no part of the draft.
    const notADay = [ids.starts, ids.ends].find(
      (id) => control(form.current, id)?.getAttribute('aria-invalid') === 'true',
    );
    const focus = checked.focus ?? notADay ?? null;
    say({ ...checked, focus });
    if (!focus) onDone();
  }

  return (
    <form ref={form} className="key-form" noValidate id="key-form" onSubmit={submit}>
      {note && <Callout tone="warning">{note}</Callout>}
      <FormField
        id={ids.name}
        label={t('settings.keys.name')}
        help={t('settings.keys.name_help')}
        error={faults.name}
        autoComplete="off"
        placeholder={t('settings.keys.name_placeholder')}
        value={name}
        onChange={(e) => {
          change({ name: e.currentTarget.value });
          mended('name');
        }}
      />
      <Part title={t('settings.keys.about.opens')}>
        {locked ? (
          <Callout tone="info">{t('settings.keys.calendar_locked')}</Callout>
        ) : (
          <p className="fui-field__help">{t('settings.keys.row.help')}</p>
        )}
        <Columns
          className="key-cols--rows"
          names={[t('settings.keys.row.area'), t('settings.keys.row.permission'), t('settings.keys.row.access')]}
        />
        <PermissionRows
          catalogue={catalogue}
          draft={draft}
          locked={locked}
          faults={faults}
          onMended={() => mended('rows', 'row')}
          onSaid={setSaid}
          onFocus={focusNext}
        />
      </Part>
      <Part title={t('settings.keys.about.whose')} titleId="key-whose-label">
        <PeopleChoice
          value={people}
          offered={catalogue.mayEveryone}
          before={was?.people}
          onChange={(next) => {
            change({ people: next });
            mended('people');
          }}
        />
        <Problem id="key-field-err">{faults.people}</Problem>
      </Part>
      <Part title={t('settings.keys.about.from')}>
        <p className="fui-field__help" id="key-address-help">
          {t('settings.keys.address.help')}
        </p>
        <Columns
          className="key-cols--addresses"
          names={[t('settings.keys.address.operator'), t('settings.keys.address.value')]}
          hidden={!draft.addresses.length}
        />
        <Addresses draft={draft} faults={faults.address} onFocus={focusNext} />
      </Part>
      <Part title={t('settings.keys.about.when')}>
        <Days draft={draft} faults={faults} onMended={mended} />
      </Part>
      <Problem id="key-field-err">{faults.form}</Problem>
      <div className="form-actions key-form__end">
        <Button variant="primary" type="submit">
          {t('settings.keys.to_summary')}
          <Icon name="chevronRight" size={14} />
        </Button>
        <Button variant="ghost" href={list}>
          {t('common.cancel')}
        </Button>
      </div>
      <p className="sr-only" role="status">
        {said}
      </p>
    </form>
  );
}

/** A control of the form by its id. */
const control = (form: HTMLFormElement | null, id: string) =>
  form?.elements.namedItem(id) as HTMLInputElement | null | undefined;

/** Gives the focus to a control once the form is drawn again: it may be one that is only then there. A select that cannot
 *  be changed leaves it to the button that takes its row away. */
function useFocusNext(form: { current: HTMLFormElement | null }) {
  const [wanted, setWanted] = useState<{ id: string } | null>(null);
  useLayoutEffect(() => {
    if (!wanted) return;
    const asked = control(form.current, wanted.id);
    (asked?.disabled ? control(form.current, `${wanted.id}-remove`) : asked)?.focus();
  }, [wanted]);
  return (id: string) => setWanted({ id });
}

// ---------------------------------------------------------------- the form's parts

interface PartProps {
  title: string;
  titleId?: string;
  children: ReactNode;
}
const Part = ({ title, titleId, children }: PartProps) => (
  <fieldset className="key-part">
    <legend className="key-part__title" id={titleId}>
      {title}
    </legend>
    {children}
  </fieldset>
);

/** The columns' names over rows of selects. The selects carry their own names, so these are for the eye. */
const Columns = ({ className, names, hidden }: { className: string; names: string[]; hidden?: boolean }) => (
  <div className={cn('key-cols', className)} aria-hidden="true" hidden={hidden}>
    {names.map((name) => (
      <span key={name}>{name}</span>
    ))}
  </div>
);

const Select = ({ className, ...props }: SelectHTMLAttributes<HTMLSelectElement>) => (
  <select {...props} className={cn('fui-field__input', className)} />
);
const Remove = ({ id, label, onClick }: { id: string; label: string; onClick: () => void }) => (
  <Button
    variant="icon"
    className="key-row__remove"
    id={id}
    aria-label={label}
    title={t('settings.keys.row.remove')}
    onClick={onClick}
  >
    <Icon name="x" size={14} />
  </Button>
);

// ---------------------------------------------------------------- what it opens

interface PermissionRowsProps {
  catalogue: Catalogue;
  draft: Draft;
  /** A calendar key stays what it is. */
  locked: boolean;
  faults: Faults;
  onMended: () => void;
  /** Something to say aloud. */
  onSaid: (text: string) => void;
  onFocus: (id: string) => void;
}

function PermissionRows({ catalogue, draft, locked, faults, onMended, onSaid, onFocus }: PermissionRowsProps) {
  const { rows, people } = draft;
  const more = !locked && offered(catalogue, rows).some((group) => catalogue.givable(group).length > 0);

  function add() {
    addRow(draft);
    onFocus(ids.row(rows.length));
    onSaid(t('settings.keys.row.added', { n: rows.length + 1 }));
  }
  function remove(row: Row, at: number) {
    removeRow(draft, row);
    onFocus(ids.row(Math.max(0, Math.min(at, rows.length - 2))));
    onSaid(row.group ? t('settings.keys.row.removed', { name: nameOf(catalogue, row) }) : '');
  }
  function forEveryone(at: number) {
    change({ people: 'everyone' });
    onFocus(ids.row(at));
    onSaid(t('settings.keys.row.now_everyone'));
  }

  return (
    <>
      <ul className="key-rows">
        {rows.map((row, i) => (
          <PermissionRow
            key={row.key}
            catalogue={catalogue}
            row={row}
            index={i}
            groups={offered(catalogue, rows, row)}
            locked={locked}
            fault={faults.row?.[row.key]}
            needsEveryone={needsEveryone(catalogue, row, people)}
            onChange={(next) => {
              setRow(draft, next);
              onMended();
            }}
            onRemove={() => remove(row, i)}
            onEveryone={() => forEveryone(i)}
          />
        ))}
      </ul>
      <Problem id="key-rows-err">{faults.rows}</Problem>
      <div>
        {more && (
          <Button size="sm" className="key-add" disabled={rows.some((row) => !row.group)} onClick={add}>
            <Icon name="plus" size={13} />
            {t('settings.keys.row.add')}
          </Button>
        )}
      </div>
    </>
  );
}

interface PermissionRowProps {
  catalogue: Catalogue;
  row: Row;
  index: number;
  /** What it may be. */
  groups: Group[];
  locked: boolean;
  fault?: string;
  needsEveryone: boolean;
  onChange: (row: Row) => void;
  onRemove: () => void;
  onEveryone: () => void;
}

function PermissionRow({
  catalogue,
  row,
  index,
  groups,
  locked,
  fault,
  needsEveryone,
  onChange,
  onRemove,
  onEveryone,
}: PermissionRowProps) {
  const id = ids.row(index),
    n = index + 1;
  const group = catalogue.group(row.group);
  const area = areaOf(catalogue, row),
    name = nameOf(catalogue, row);
  const unknown = !!row.group && !group,
    held = isHeld(catalogue, row);
  const stuck = locked || !held;
  const levels = held ? catalogue.givable(group).map(({ level }) => level) : [];
  const choose = <option value="">{t('settings.keys.row.choose')}</option>;

  const areas = catalogue.areas.filter(({ key }) => groups.some((one) => one.area === key));

  return (
    <li className="key-row">
      <Select
        className="key-row__area"
        id={`${id}-area`}
        aria-label={t('settings.keys.row.area_n', { n })}
        disabled={stuck || unknown}
        value={area}
        onChange={(e) => onChange(withArea(catalogue, row, e.currentTarget.value))}
      >
        {!row.group && choose}
        {areas.map(({ key, label }) => (
          <option key={key} value={key}>
            {label}
          </option>
        ))}
      </Select>
      <Select
        className="key-row__what"
        id={id}
        aria-label={t('settings.keys.row.what', { n })}
        aria-describedby={`${id}-said`}
        disabled={stuck}
        value={row.group ?? ''}
        onChange={(e) => onChange(withGroup(catalogue, row, e.currentTarget.value))}
      >
        {!row.group && choose}
        <GroupOptions catalogue={catalogue} groups={groups} area={area} />
        {/* One this page has no words for (a key made by a newer FinStats) is shown as the API writes it. */}
        {unknown && <option value={row.group!}>{permissionOf(row)}</option>}
      </Select>
      <Select
        className="key-row__level"
        id={`${id}-level`}
        aria-label={group ? t('settings.keys.row.level', { name }) : t('settings.keys.row.access')}
        disabled={locked || levels.length < 2}
        value={row.group ? row.level : ''}
        onChange={(e) => onChange({ ...row, level: e.currentTarget.value as Level })}
      >
        {row.group &&
          (levels.length ? levels : [row.level]).map((level) => (
            <option key={level} value={level}>
              {levelWord(level)}
            </option>
          ))}
      </Select>
      {!locked && (
        <Remove
          id={ids.removeRow(index)}
          label={row.group ? t('settings.keys.row.remove_named', { name }) : t('settings.keys.row.remove')}
          onClick={onRemove}
        />
      )}
      <div className="key-row__said" id={`${id}-said`}>
        {row.group &&
          catalogue.opens(permissionOf(row)).map((what) => (
            <p key={what} className="fui-field__help">
              {what}
            </p>
          ))}
        {fault && <InlineError id={`${id}-err`}>{fault}</InlineError>}
        {!held && (
          <p className="key-row__trouble">
            <Icon name="alert" size={14} />
            <span>{t('settings.keys.row.not_held')}</span>
          </p>
        )}
        {needsEveryone && (
          <div className="key-row__trouble">
            <Icon name="alert" size={14} />
            <span>{t('settings.keys.row.needs_everyone', { name })}</span>
            <Button size="sm" id={ids.everyone(index)} onClick={onEveryone}>
              {t('settings.keys.row.make_everyone')}
            </Button>
          </div>
        )}
      </div>
    </li>
  );
}

/** The permissions of the area chosen. Before one is, every permission under its area: either select may be used first. */
function GroupOptions({ catalogue, groups, area }: { catalogue: Catalogue; groups: Group[]; area: string }) {
  const optionsOf = (key: string) =>
    groups
      .filter((group) => group.area === key)
      .map((group) => (
        <option key={group.key} value={group.key}>
          {group.label}
        </option>
      ));
  if (area) return optionsOf(area);
  return catalogue.areas.map(({ key, label }) => {
    const options = optionsOf(key);
    return (
      options.length > 0 && (
        <optgroup key={key} label={label}>
          {options}
        </optgroup>
      )
    );
  });
}

// ---------------------------------------------------------------- whose data

interface PeopleChoiceProps {
  value: People;
  /** This person may see everybody's, and so may give it. */
  offered: boolean;
  /** What the key being changed was made for. */
  before?: People;
  onChange: (people: People) => void;
}

const PEOPLE: Record<People, { label: string; help: string }> = {
  me: { label: t('settings.keys.whose.me'), help: t('settings.keys.whose.me_help') },
  everyone: { label: t('settings.keys.whose.everyone'), help: t('settings.keys.whose.everyone_help') },
};

function PeopleChoice({ value, offered, before, onChange }: PeopleChoiceProps) {
  if (!offered) {
    const why = before === 'everyone' ? t('settings.keys.whose.only_me_now') : t('settings.keys.whose.only_me');
    return (
      <div id="key-people">
        <p className="fui-field__help">{why}</p>
      </div>
    );
  }
  return (
    <div id="key-people">
      <Select
        id={ids.people}
        aria-labelledby="key-whose-label"
        aria-describedby="key-whose-help"
        value={value}
        onChange={(e) => onChange(e.currentTarget.value as People)}
      >
        {Object.entries(PEOPLE).map(([people, { label }]) => (
          <option key={people} value={people}>
            {label}
          </option>
        ))}
      </Select>
      <p className="fui-field__help" id="key-whose-help">
        {PEOPLE[value].help}
      </p>
    </div>
  );
}

// ---------------------------------------------------------------- from where

const OPERATORS: Record<Operator, { label: string; example: string }> = {
  allow: { label: t('settings.keys.address.is_in'), example: '192.168.1.0/24' },
  deny: { label: t('settings.keys.address.is_not_in'), example: '192.168.1.40' },
};

interface AddressesProps {
  draft: Draft;
  faults: Faults['address'];
  onFocus: (id: string) => void;
}

function Addresses({ draft, faults, onFocus }: AddressesProps) {
  const { addresses } = draft;
  function add() {
    addAddress(draft);
    onFocus(ids.address(addresses.length));
  }
  function remove(address: Address, at: number) {
    removeAddress(draft, address);
    onFocus(addresses.length > 1 ? ids.address(Math.min(at, addresses.length - 2)) : 'key-address-add');
  }

  return (
    <>
      <ul className="key-addresses">
        {addresses.map((address, i) => (
          <AddressRow
            key={address.key}
            address={address}
            index={i}
            fault={faults?.[address.key]}
            onChange={(next) => setAddress(draft, next)}
            onRemove={() => remove(address, i)}
          />
        ))}
      </ul>
      <div>
        <Button size="sm" className="key-add" id="key-address-add" onClick={add}>
          <Icon name="plus" size={13} />
          {t('settings.keys.address.add')}
        </Button>
      </div>
    </>
  );
}

interface AddressRowProps {
  address: Address;
  index: number;
  fault?: string;
  onChange: (address: Address) => void;
  onRemove: () => void;
}

function AddressRow({ address, index, fault, onChange, onRemove }: AddressRowProps) {
  const id = ids.address(index),
    n = index + 1;
  return (
    <li className="key-address">
      <Select
        className="key-address__op"
        id={`${id}-op`}
        aria-label={t('settings.keys.address.op', { n })}
        value={address.op}
        onChange={(e) => onChange({ ...address, op: e.currentTarget.value as Operator })}
      >
        {Object.entries(OPERATORS).map(([op, { label }]) => (
          <option key={op} value={op}>
            {label}
          </option>
        ))}
      </Select>
      <input
        className="fui-field__input mono"
        id={id}
        type="text"
        autoComplete="off"
        autoCapitalize="none"
        spellCheck="false"
        placeholder={OPERATORS[address.op].example}
        aria-label={t('settings.keys.address.label', { n })}
        aria-invalid={fault ? true : undefined}
        aria-describedby={fault ? `${id}-err` : 'key-address-help'}
        value={address.value}
        onChange={(e) => onChange({ ...address, value: e.currentTarget.value })}
      />
      <Remove id={`${id}-remove`} label={t('settings.keys.address.remove', { n })} onClick={onRemove} />
      {fault && <InlineError id={`${id}-err`}>{fault}</InlineError>}
    </li>
  );
}

// ---------------------------------------------------------------- when

const LENGTH_OPTIONS = [
  ...(Object.keys(LENGTHS) as Length[]).map((value) => ({ value, label: t(`settings.keys.length.${value}`) })),
  { value: 'never' as Length, label: t('settings.keys.length.never') },
  { value: 'day' as Length, label: t('settings.keys.length.day') },
];

interface DaysProps {
  draft: Draft;
  faults: Faults;
  onMended: (field: keyof Faults) => void;
}

/** How long, and the two days it comes to. */
function Days({ draft: { startDay, endDay, length }, faults, onMended }: DaysProps) {
  return (
    <>
      <div>
        <ChipChoice
          label={t('settings.keys.length.label')}
          options={LENGTH_OPTIONS}
          value={length}
          onChange={(next) => {
            setLength(next);
            onMended('ends');
          }}
        />
      </div>
      <div className="key-days">
        <div>
          <DayField
            id={ids.starts}
            label={t('settings.keys.starts')}
            value={startDay}
            onChange={(day) => {
              change({ startDay: day });
              onMended('starts');
            }}
          />
          <Problem id="key-field-err">{faults.starts}</Problem>
        </div>
        <div>
          <DayField
            id={ids.ends}
            label={t('settings.keys.ends')}
            value={endDay}
            onChange={(day) => {
              setEndDay(day);
              onMended('ends');
            }}
          />
          <Problem id="key-ends-err">{faults.ends}</Problem>
        </div>
      </div>
    </>
  );
}

/** FinUI's date picker, writing and reading days in the format chosen in Appearance. */
function DayField(props: Pick<DatePickerProps, 'id' | 'label' | 'value' | 'onChange'> & { label: string }) {
  const format = dateFormatChoice();
  const ours = format && {
    format: (day: string) => calendarDate(parseDay(day)),
    parse: (text: string) => dayAsWritten(text, format),
  };
  return <DatePicker {...props} {...ours} />;
}
