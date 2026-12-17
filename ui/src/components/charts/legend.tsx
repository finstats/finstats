export interface LegendItem {
  label: string;
  color: string;
  value?: string | null;
}

/** Which colour is what, under a chart. */
export function Legend({ items }: { items: LegendItem[] }) {
  return (
    <ul className="legend">
      {items.map((item) => (
        <li key={item.label}>
          <span className="legend-swatch" style={{ background: item.color }} />
          {item.label}
          {item.value != null && <span className="legend-value mono">{item.value}</span>}
        </li>
      ))}
    </ul>
  );
}
