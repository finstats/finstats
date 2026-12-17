// Dialogs opened from anywhere (a row pressed, a menu's choice), without the page keeping one ready:
//
//   openDialog((dialog) => <PlayModal {...dialog} play={play} />);
//
// where PlayModal draws FinUI's <Modal open={open} onClose={onClose}>. One that belongs to a page can be drawn by it.

import { type ReactNode, useEffect, useState } from 'react';
import { onRouteChange } from './router';
import { shared, useShared } from './store';

export interface DialogProps { open: boolean; onClose: () => void }
type Draw = (dialog: DialogProps) => ReactNode;
interface Opened { id: number; draw: Draw; open: boolean }

const opened = shared<Opened[]>([]);
let ids = 0;
/** Longer than a dialog takes to fade away. */
const GONE_MS = 400;

/** Opens a dialog over the page; answers how to close it. Going to another page closes it too. */
export function openDialog(draw: Draw): () => void {
  const id = ++ids;
  opened.set([...opened.get(), { id, draw, open: true }]);
  return () => closeDialog(id);
}

function closeDialog(id: number): void {
  if (!opened.get().some((d) => d.id === id && d.open)) return;
  opened.set(opened.get().map((d) => (d.id === id ? { ...d, open: false } : d)));
  setTimeout(() => opened.set(opened.get().filter((d) => d.id !== id)), GONE_MS);
}

/** Every dialog open now closes when the page under it goes: left open, it stayed over the next one. */
const closeDialogs = () => { for (const d of opened.get()) closeDialog(d.id); };

/** Where they are drawn: once, in the app. */
export function Dialogs() {
  const all = useShared(opened);
  useEffect(() => onRouteChange(closeDialogs), []);
  return all.map((d) => <Dialog key={d.id} {...d} />);
}

function Dialog({ id, draw, open }: Opened) {
  const [onClose] = useState(() => () => closeDialog(id));
  return draw({ open, onClose });
}
