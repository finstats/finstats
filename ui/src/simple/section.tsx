import type { ReactNode } from 'react';

export interface SectionProps {
  id: string;
  title: string;
  /** A line beside its name. */
  note?: ReactNode;
  /** Its controls, on the right. */
  tools?: ReactNode;
  className?: string;
  hidden?: boolean;
  children: ReactNode;
}

/** A part of Simple mode's home: a header row with its name, and what it shows. */
export function Section({ id, title, note, tools, className = 'simple-section', hidden, children }: SectionProps) {
  return (
    <section className={className} id={id} aria-label={title} hidden={hidden}>
      <div className="simple-head">
        <h2 className="simple-head__title">
          {title}
          {note !== undefined && <span className="simple-head__note">{note}</span>}
        </h2>
        {tools && <div className="simple-head__tools">{tools}</div>}
      </div>
      {children}
    </section>
  );
}
