// The dialogs about a key: a question before something that cannot be taken back, its permissions as a text to carry
// elsewhere, keeping them as a template, and reading such a text back in. Each is opened by the function at its end.

import { type ChangeEvent, type FormEvent, type ReactNode, type Ref, useRef, useState } from 'react';
import { Button } from '@/components/ui/button';
import { CodeBlock } from '@/components/ui/code-block';
import { FormField, TextArea } from '@/components/ui/field';
import { Icon } from '@/components/ui/icon';
import { Modal } from '@/components/ui/modal';
import { api, type ApiError } from '@/lib/api';
import { type DialogProps, openDialog } from '@/lib/dialogs';
import { t } from '@/lib/i18n';
import { Problem, useForm, useSave } from './common';
import { exported, type KeyDefinition, readExport, type SavedTemplate } from './key-words';

const Actions = ({ children }: { children: ReactNode }) => <div className="form-actions key-ask">{children}</div>;
const Cancel = ({ ref, onClick }: { ref?: Ref<HTMLButtonElement>; onClick: () => void }) => (
  <Button ref={ref} variant="ghost" onClick={onClick}>
    {t('common.cancel')}
  </Button>
);

// ---------------------------------------------------------------- a question

interface Question {
  title: string;
  text: string;
  /** The word on the button that does it, and what it says meanwhile. */
  yes: string;
  doing: string;
  danger?: boolean;
  /** What it fails with is said in the dialog, which then stays. */
  act: () => Promise<void>;
}

function AskDialog({ open, onClose, title, text, yes, doing, danger, act }: Question & DialogProps) {
  const no = useRef<HTMLButtonElement>(null);
  const acting = useSave();
  const go = async () => {
    if (await acting.run(act)) onClose();
  };

  return (
    <Modal open={open} onClose={onClose} title={title} initialFocus={no}>
      <div className="stack">
        <p>{text}</p>
        <Problem id="key-ask-err">{acting.error?.message}</Problem>
        <Actions>
          <Cancel ref={no} onClick={onClose} />
          <Button variant={danger ? 'danger' : 'primary'} busy={acting.busy && doing} onClick={go}>
            {yes}
          </Button>
        </Actions>
      </div>
    </Modal>
  );
}
export const ask = (question: Question) => openDialog((dialog) => <AskDialog {...dialog} {...question} />);

// ---------------------------------------------------------------- an export

/** A file of `text`, made here and of this text alone. */
function download(text: string, name: string): void {
  const url = URL.createObjectURL(new Blob([text], { type: 'application/json' }));
  const link = document.createElement('a');
  link.href = url;
  link.download = name;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}
/** Letters and digits of the key's own name. */
const fileName = (name: string) =>
  `${
    name
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-|-$/g, '') || 'key'
  }.finstats-key.json`;

function ExportDialog({ open, onClose, definition }: DialogProps & { definition: KeyDefinition }) {
  const done = useRef<HTMLButtonElement>(null);
  const text = exported(definition);
  const title = t('settings.keys.export.title', { name: definition.name });

  return (
    <Modal open={open} onClose={onClose} title={title} initialFocus={done}>
      <div className="stack key-export">
        <p className="fui-field__help">{t('settings.keys.export.help')}</p>
        <CodeBlock label={title} panes={[{ key: 'json', label: 'JSON', text, wrap: true }]} />
        <Actions>
          <Button size="sm" onClick={() => download(text, fileName(definition.name))}>
            <Icon name="download" size={13} />
            {t('settings.keys.export.download')}
          </Button>
          <Button ref={done} variant="ghost" onClick={onClose}>
            {t('common.close')}
          </Button>
        </Actions>
      </div>
    </Modal>
  );
}
/** What a key may do, as a text to keep or to carry to another FinStats. */
export const openExport = (definition: KeyDefinition) =>
  openDialog((dialog) => <ExportDialog {...dialog} definition={definition} />);

// ---------------------------------------------------------------- a template of one's own

interface TemplateDialogProps {
  definition: KeyDefinition;
  onSaved: (template: SavedTemplate) => void;
}

function TemplateDialog({
  open,
  onClose,
  definition: { name, permissions, people },
  onSaved,
}: TemplateDialogProps & DialogProps) {
  const form = useForm<'name'>('key-template');
  const input = useRef<HTMLInputElement>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function submit(e: FormEvent) {
    e.preventDefault();
    form.accept();
    setError(null);
    setSaving(true);
    try {
      const template = await api.post('/keys/templates', { name: form.text('name'), permissions, people });
      onClose();
      onSaved(template);
    } catch (e) {
      const { field, message } = e as ApiError;
      setSaving(false);
      if (field === 'name') form.refuse({ name: message });
      else setError(message);
    }
  }

  return (
    <Modal open={open} onClose={onClose} title={t('settings.keys.template.title')} initialFocus={input}>
      <form ref={form.ref} className="stack" noValidate onSubmit={submit}>
        <FormField
          {...form.field('name')}
          ref={input}
          label={t('settings.keys.template.name')}
          help={t('settings.keys.template.help')}
          autoComplete="off"
          defaultValue={name}
        />
        <Problem id="key-template-err">{error}</Problem>
        <Actions>
          <Cancel onClick={onClose} />
          <Button variant="primary" type="submit" busy={saving && t('settings.common.saving')}>
            {t('settings.keys.template.save')}
          </Button>
        </Actions>
      </form>
    </Modal>
  );
}
/** Keeps what a key may do, and whose data, to start new keys from. */
export const saveAsTemplate = (definition: KeyDefinition, onSaved: TemplateDialogProps['onSaved']) =>
  openDialog((dialog) => <TemplateDialog {...dialog} definition={definition} onSaved={onSaved} />);

// ---------------------------------------------------------------- an import

/** An export is a few lines; anything larger is something else. */
const MOST_BYTES = 100_000;

function ImportDialog({ open, onClose, onRead }: DialogProps & { onRead: (definition: KeyDefinition) => void }) {
  const input = useRef<HTMLTextAreaElement>(null);
  const [text, setText] = useState('');
  const [bad, setBad] = useState(false);

  async function readFile(e: ChangeEvent<HTMLInputElement>) {
    const file = e.currentTarget.files?.[0];
    if (!file) return;
    const tooLarge = file.size > MOST_BYTES;
    setText(tooLarge ? '' : await file.text());
    setBad(tooLarge);
    input.current!.focus();
  }
  function submit(e: FormEvent) {
    e.preventDefault();
    const definition = readExport(input.current!.value);
    if (!definition) {
      setBad(true);
      input.current!.focus();
      return;
    }
    onClose();
    onRead(definition);
  }

  return (
    <Modal open={open} onClose={onClose} title={t('settings.keys.import.title')} initialFocus={input}>
      <form className="stack" noValidate onSubmit={submit}>
        <TextArea
          ref={input}
          id="key-import-text"
          className="mono"
          label={t('settings.keys.import.text')}
          help={t('settings.keys.import.help')}
          rows={9}
          spellCheck="false"
          placeholder={'{ "permissions": ["activity:read"], "people": "me" }'}
          value={text}
          onChange={(e) => setText(e.currentTarget.value)}
        />
        <div>
          <Button as="label" size="sm" htmlFor="key-import-file">
            <Icon name="upload" size={13} />
            {t('settings.keys.import.file')}
          </Button>
          <input
            type="file"
            id="key-import-file"
            accept=".json,application/json"
            className="sr-only"
            onChange={readFile}
          />
        </div>
        <Problem id="key-import-err">{bad && t('settings.keys.import.bad')}</Problem>
        <Actions>
          <Cancel onClick={onClose} />
          <Button variant="primary" type="submit">
            {t('settings.keys.import.go')}
          </Button>
        </Actions>
      </form>
    </Modal>
  );
}
/** Reads an export, typed in or from a file. Nothing is made of it here. */
export const openImport = (onRead: (definition: KeyDefinition) => void) =>
  openDialog((dialog) => <ImportDialog {...dialog} onRead={onRead} />);
