import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { bytes } from '../libraryModel'

export type ToolArguments = Record<string, string | number | boolean>
export type ToolScope = { project: string; permission?: number }
type Field = {
  id: string
  label: string
  control:
    | { kind: 'text'; bytes: number }
    | { kind: 'integer'; minimum: number; maximum: number }
    | { kind: 'boolean' }
    | { kind: 'choice'; options: string[] }
}
type Values = Record<string, string>
type Definition = { tool: string; digest: string; inputs: Field[]; defaults?: Values | null }
type Props = {
  scope: ToolScope
  id: string
  digest: string
  tool: string
  count: number
  exhausted: boolean
  blocked: (text: string) => boolean
  save?: (choices: Values) => void
  call: (args: ToolArguments) => void
}

function parse(control: Field['control'], raw: string) {
  switch (control.kind) {
    case 'text':
      return raw.trim() && bytes(raw) <= control.bytes ? raw : undefined
    case 'choice':
      return control.options.includes(raw) ? raw : undefined
    case 'boolean':
      return raw === 'true' ? true : raw === 'false' ? false : undefined
    case 'integer': {
      const n = Number(raw)
      return String(n) === raw &&
        Number.isSafeInteger(n) &&
        n >= control.minimum &&
        n <= control.maximum
        ? n
        : undefined
    }
  }
}

export function ToolInputs({
  scope: { project, permission },
  id,
  tool,
  digest,
  count,
  blocked,
  save,
  call,
  exhausted,
}: Props) {
  const [form, load] = useState<Definition>()
  const [values, set] = useState<Values>({})
  const [failed, fail] = useState(false)
  useEffect(() => {
    let cancelled = false
    fail(false)
    // The picker gets names and counts. Fetch this tool's signed fields and
    // choices only after selection, never from a server response.
    void invoke<Definition>('addons', {
      request: { project, permission, id, tool, digest, op: 'toolForm' },
    })
      .then((view) => {
        if (cancelled) return
        if (
          view.tool !== tool ||
          view.digest !== digest ||
          view.inputs.length !== count ||
          count < 1 ||
          count > 8
        )
          throw Error()
        load(view)
        set(view.defaults ?? {})
      })
      .catch(() => {
        if (!cancelled) fail(true)
      })
    return () => {
      cancelled = true
    }
  }, [project, permission, id, tool, digest, count])
  if (failed)
    return (
      <small role="alert">
        Could not verify this input form. Refresh the list and check the tool grant.
      </small>
    )
  if (!form || form.digest !== digest || form.tool !== tool)
    return <small role="status">Verifying signed fields…</small>
  const args: ToolArguments = {}
  const choices: Values = {}
  let invalid = false
  const fields = form.inputs.map(({ id: key, label, control }) => {
    const value = Object.hasOwn(values, key) ? values[key] : ''
    const change = (raw: string) => set({ ...values, [key]: raw })
    const parsed = parse(control, value)
    const sensitive = blocked(value)
    invalid ||= sensitive
    if (parsed !== undefined && !sensitive) {
      args[key] = parsed
      if (control.kind === 'choice') choices[key] = value
    }
    const error = !!value && (parsed === undefined || sensitive)
    return (
      <div key={key}>
        <label>
          {label}
          {control.kind === 'text' ? (
            <textarea
              rows={3}
              value={value}
              spellCheck={false}
              autoComplete="off"
              onChange={(e) => change(e.target.value)}
              aria-invalid={error}
            />
          ) : control.kind === 'integer' ? (
            <input
              type="number"
              min={control.minimum}
              max={control.maximum}
              step={1}
              value={value}
              autoComplete="off"
              onChange={(e) => change(e.target.value)}
              aria-invalid={error}
            />
          ) : (
            <select value={value} onChange={(e) => change(e.target.value)} aria-invalid={error}>
              <option value="">Choose a value</option>
              {control.kind === 'boolean' ? (
                <>
                  <option value="true">Yes</option>
                  <option value="false">No</option>
                </>
              ) : (
                control.options.map((option) => (
                  <option key={option} value={option}>
                    {option}
                  </option>
                ))
              )}
            </select>
          )}
        </label>
        {control.kind === 'text' && (
          <small>
            {bytes(value)} / {control.bytes} bytes
          </small>
        )}
        {control.kind === 'integer' && (
          <small>
            Whole number from {control.minimum} to {control.maximum}
          </small>
        )}
      </div>
    )
  })
  const size = bytes(JSON.stringify(args))
  const canSave = save && form.inputs.some((field) => field.control.kind === 'choice')
  return (
    <div className="ah-entry">
      <small>All fields are required. Enter ordinary values only. Keep credentials out.</small>
      {fields}
      {invalid && (
        <small role="alert">Remove possible credentials or hidden control characters.</small>
      )}
      {size > 8192 && (
        <small role="alert">Shorten the combined input to 8 KiB including field names.</small>
      )}
      {canSave && (
        <details>
          <summary>Project tool defaults</summary>
          <small>
            Save only the selected list options for this project. Text, numbers and yes or no
            answers stay temporary. Saving replaces prior choices and clears unsaved input.
          </small>
          <div className="ah-actions">
            <button
              type="button"
              disabled={!Object.keys(choices).length || invalid}
              onClick={() => save(choices)}
            >
              Save selected choices
            </button>
            <button
              type="button"
              disabled={!form.defaults || !Object.keys(form.defaults).length}
              onClick={() => save({})}
            >
              Clear saved choices
            </button>
          </div>
        </details>
      )}
      <small>Approved calls count toward daily limits even if they fail.</small>
      <button
        type="button"
        className="primary"
        disabled={exhausted || invalid || Object.keys(args).length !== count || size > 8192}
        onClick={() => call(args)}
      >
        Review tool call
      </button>
    </div>
  )
}
