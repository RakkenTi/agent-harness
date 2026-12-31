import { useState } from 'react'
import { ChartBar, Table2 } from 'lucide-react'
import { bytes } from '../libraryModel'

type Cell = string | number | boolean
export type ToolTable = { columns: string[]; rows: Cell[][] }

// The native protocol admits a small table only. Keep the same limits on the
// view boundary and never use server content as view names, styles or actions.
export function toolTable(data: unknown, display: (s: string) => string): ToolTable | undefined {
  if (!data || typeof data !== 'object' || Object.keys(data).length !== 2) return
  const { columns, rows } = data as Partial<ToolTable>
  if (
    !Array.isArray(columns) ||
    !columns.length ||
    columns.length > 8 ||
    !Array.isArray(rows) ||
    !rows.length ||
    rows.length > 100 ||
    !columns.every(
      (v) => typeof v === 'string' && v.trim() && bytes(v) <= 80 && !/[\r\n\t]/.test(v),
    ) ||
    !rows.every(
      (row) =>
        Array.isArray(row) &&
        row.length === columns.length &&
        row.every(
          (v) =>
            typeof v === 'boolean' ||
            Number.isSafeInteger(v) ||
            (typeof v === 'string' && v.trim() && bytes(v) <= 512),
        ),
    ) ||
    bytes(JSON.stringify(data)) > 32768
  )
    return
  const names = columns.map(display)
  if (new Set(names.map((v) => v.toLowerCase())).size !== names.length) return
  return {
    columns: names,
    rows: rows.map((row) => row.map((v) => (typeof v === 'string' ? display(v) : v))),
  }
}

function categories({ columns, rows }: ToolTable) {
  if (rows.length < 2) return -1
  return columns.findIndex((_, index) => {
    const labels = rows.map((row) => row[index])
    return (
      labels.every((v) => typeof v === 'string' && v.length <= 80 && !/[\n\r\t]/.test(v)) &&
      new Set(labels).size === labels.length
    )
  })
}

function Bars({
  table,
  rows,
  label,
  metric,
}: {
  table: ToolTable
  rows: Cell[][]
  label: number
  metric: number
}) {
  // Keep a common zero baseline and the full result scale across local filters.
  const values = table.rows.map((row) => Number(row[metric]))
  const low = Math.min(0, ...values)
  const high = Math.max(0, ...values)
  const offset = (value: number) => ((value - low) / (high - low || 1)) * 100
  const zero = offset(0)
  return (
    <figure className="ah-chart">
      <figcaption>
        <strong>
          {table.columns[metric]} by {table.columns[label]}
        </strong>
        <small>{low === high ? 'All values are zero' : `Full scale · ${low} to ${high}`}</small>
      </figcaption>
      <ul>
        {rows.map((row) => {
          const value = Number(row[metric])
          const end = offset(value)
          return (
            <li key={String(row[label])}>
              <span>{row[label]}</span>
              <span className="ah-track" aria-hidden="true">
                <span className="ah-baseline" style={{ left: zero + '%' }} />
                <span
                  className={value < 0 ? 'ah-bar negative' : 'ah-bar'}
                  style={{
                    left: Math.min(zero, end) + '%',
                    width: Math.abs(zero - end) + '%',
                  }}
                />
              </span>
              <strong>{value}</strong>
            </li>
          )
        })}
      </ul>
    </figure>
  )
}

export function ToolReport({ table }: { table: ToolTable }) {
  const [filter, change] = useState('')
  const [chart, showChart] = useState(false)
  const [metricIndex, pick] = useState(0)
  const query = filter.trim().toLowerCase()
  const rows = table.rows.filter((row) => row.some((v) => String(v).toLowerCase().includes(query)))
  const label = categories(table)
  const metrics = table.columns
    .map((_, i) => i)
    .filter((i) => table.rows.every((row) => Number.isSafeInteger(row[i])))
  const canChart = label >= 0 && metrics.length > 0
  return (
    <div className="ah-report">
      {canChart && (
        <div role="group" aria-label="Tool result view" className="ah-actions">
          <button type="button" aria-pressed={!chart} onClick={() => showChart(false)}>
            <Table2 /> Table
          </button>
          <button type="button" aria-pressed={chart} onClick={() => showChart(true)}>
            <ChartBar /> Chart
          </button>
        </div>
      )}
      {chart && metrics.length > 1 && (
        <label>
          Chart value
          <select value={metricIndex} onChange={(event) => pick(Number(event.target.value))}>
            {metrics.map((metric, i) => (
              <option key={metric} value={i}>
                {table.columns[metric]}
              </option>
            ))}
          </select>
        </label>
      )}
      <input
        type="search"
        aria-label="Find in tool results"
        placeholder="Filter results"
        value={filter}
        onChange={(event) => change(event.target.value)}
      />
      <small role="status">
        {rows.length ? `${rows.length} of ${table.rows.length} rows` : 'No matching rows'}
      </small>
      {rows.length > 0 && (
        <div tabIndex={0} role="region" aria-label="Tool data">
          {chart && canChart ? (
            <Bars table={table} rows={rows} label={label} metric={metrics[metricIndex]} />
          ) : (
            <table aria-label="Tool results">
              <thead>
                <tr>
                  {table.columns.map((name, i) => (
                    <th key={i} scope="col">
                      {name}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {rows.map((row, i) => (
                  <tr key={i}>
                    {row.map((value, j) => (
                      <td key={j}>{String(value)}</td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </div>
      )}
    </div>
  )
}
