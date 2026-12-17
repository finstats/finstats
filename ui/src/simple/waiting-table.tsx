import { DataTable, type DataTableProps } from '@/components/ui/data-table';
import { SkeletonLine } from '@/components/ui/skeleton';

type WaitingTableProps<Row> = Pick<DataTableProps<Row>, 'columns' | 'server' | 'dense'> & {
  /** How many rows to hold room for. */
  rows: number;
};

/** A table before its rows are known: its own headings, and a bar where each cell's words will be. */
export function WaitingTable<Row>({ rows, columns, ...props }: WaitingTableProps<Row>) {
  return (
    <DataTable
      {...props}
      className="simple-table"
      filter={false}
      rows={Array.from({ length: rows }, (_, i) => i)}
      rowKey={(i) => i}
      columns={columns.map((column) => column && {
        ...column,
        value: undefined,
        cellProps: undefined,
        cell: () => <SkeletonLine width="60%" height={8} />,
      })}
    />
  );
}
