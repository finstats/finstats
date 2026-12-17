/** How much of something, from 0 to 1, as a bar in a table's cell. Any at all is wide enough to be seen. */
export function ShareBar({ share }: { share: number | null | undefined }) {
  return (
    <span className="bucket-track">
      {!!share && <span className="bucket-fill" style={{ width: `${Math.max(2, share * 100)}%` }} />}
    </span>
  );
}
