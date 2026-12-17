// What pointing at the recap's charts says, and the colours they are drawn in.

/** The one hue of the recap's bars, and the one the largest of them wears. */
export const BAR = 'var(--single)', PEAK = 'var(--peak)';

/** One value of a chart; without one, the note alone. */
export function Tip({ title, color, value, note }: { title: string; color: string; value?: string; note?: string | null }) {
  return (
    <div>
      <div className="fui-tooltip__title">{title}</div>
      <div className="fui-tooltip__row">
        <span className="fui-tooltip__key" style={{ background: color }} />
        {value && <strong>{value}</strong>}
        {note && <span>{note}</span>}
      </div>
    </div>
  );
}
