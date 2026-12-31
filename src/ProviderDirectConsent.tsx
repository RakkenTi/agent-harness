type Props = {
  checked: boolean
  onChange: (checked: boolean) => void
  lane: string
  ceilingMicros?: number
}

export function ProviderDirectConsent({ checked, onChange, lane, ceilingMicros }: Props) {
  const provider = lane === 'openai-astra' ? 'OpenAI' : lane === 'deepseek-api' ? 'DeepSeek' : null
  const available = !!provider && Number.isSafeInteger(ceilingMicros) && (ceilingMicros ?? 0) > 0
  return (
    <div>
      <label className="pr-toggle">
        <input
          type="checkbox"
          checked={available && checked}
          disabled={!available}
          onChange={(event) => onChange(event.currentTarget.checked)}
        />
        Allow paid {provider ?? 'API'} text with a local spending limit
      </label>
      {available ? (
        <p>
          Harness reserves USD {((ceilingMicros ?? 0) / 1_000_000).toFixed(6)} per request using
          full input capacity and the output limit. Your provider can bill more if pricing, account
          terms or taxes differ. This cannot guarantee prepaid coverage. The full reservation stays
          in your budget when the actual charge is unknown.
        </p>
      ) : (
        <p>Paid text requires an approved account, private text access and a current price.</p>
      )}
      <p>
        Saving this setting sends nothing. Each paid request requires separate confirmation of the
        project ID, provider, model, rates and private text preview.
      </p>
    </div>
  )
}
