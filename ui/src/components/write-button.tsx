import { type ReactNode, useState } from 'react';
import { Button } from '@/components/ui/button';
import { toast } from '@/components/ui/toast';

export interface WriteButtonProps {
  /** What pressing it sends. */
  write: () => Promise<unknown>;
  /** Draws the page again: the button is busy until that is done too. */
  onDone: () => unknown;
  /** What it says meanwhile: "Reopening…". */
  busyLabel: string;
  /** Puts the server's refusal in a sentence; without it, its own words. */
  refusal?: (error: string) => string;
  variant?: 'default' | 'ghost';
  children: ReactNode;
}

/** A small button that changes something on the server. A refusal is said in a toast, and the button is given back. */
export function WriteButton({ write, onDone, busyLabel, refusal = (error) => error, variant, children }: WriteButtonProps) {
  const [busy, setBusy] = useState(false);

  async function press() {
    setBusy(true);
    try {
      await write();
      await onDone();
    } catch (error) {
      toast({ text: refusal((error as Error).message), tone: 'critical' });
    }
    setBusy(false);
  }

  return (
    <Button size="sm" variant={variant} busy={busy && busyLabel} onClick={press}>
      {children}
    </Button>
  );
}
