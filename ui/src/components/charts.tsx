// FinStats' charts, drawn by hand as SVG. A colour follows what it stands for (a film is always series 1), comes from
// app.css' tokens, each held at 3:1 against its theme's card, and is never worn by text. Every chart can be read by
// pointing at it and with the arrow keys, and has a twin that is a table.

export { ColumnsChart, ColumnsTable } from './charts/columns';
export { Heatmap, type HeatmapProps } from './charts/heatmap';
export { HeatmapTable } from './charts/heatmap-table';
export { BucketList, LibBucketList, type BucketListProps, type LibBucketListProps } from './charts/buckets';
export { ClientMethods, MethodLegend, MethodsBar, StackedBar, type ClientMethodsRow, type StackedBarItem } from './charts/methods';
export { RadarChart, type RadarChartProps } from './charts/radar';
export { RetentionChart, RetentionTable, type Retention, type RetentionChartProps } from './charts/retention';
export { SimpleColumns, SimpleColumnsTable, type SimpleColumn } from './charts/simple-columns';
export { Sparkline } from './charts/sparkline';
export { Legend, type LegendItem } from './charts/legend';
export { METHODS, TOGETHER, TYPES, type Series } from './charts/series';
export { counted } from './charts/scale';
