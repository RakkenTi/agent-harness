// @vitest-environment jsdom
import { afterEach, expect, it, vi } from 'vitest'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { ProviderDirectConsent } from '../src/ProviderDirectConsent'

afterEach(cleanup)

it('discloses full retained USD reservation and only changes the setting on explicit input', () => {
  const onChange = vi.fn()
  const props = { lane: 'openai-astra', ceilingMicros: 16_497_536, onChange }
  const view = render(<ProviderDirectConsent {...props} checked={false} />)
  const input = screen.getByRole<HTMLInputElement>('checkbox', { name: /Allow paid OpenAI/ })
  expect(input.checked).toBe(false)
  expect(screen.getByText(/USD 16\.497536/).textContent).toMatch(/provider can bill more/)
  expect(view.container.textContent).toMatch(/full reservation stays/)
  expect(view.container.textContent).toMatch(/separate confirmation/)
  expect(onChange).not.toHaveBeenCalled()
  fireEvent.click(input)
  expect(onChange).toHaveBeenCalledWith(true)
  view.rerender(<ProviderDirectConsent {...props} checked />)
  fireEvent.click(input)
  expect(onChange).toHaveBeenLastCalledWith(false)
})

it('shows a distinct DeepSeek limit and respects a disabled billing fieldset', () => {
  render(
    <fieldset disabled>
      <ProviderDirectConsent
        lane="deepseek-api"
        checked={false}
        onChange={vi.fn()}
        ceilingMicros={319488}
      />
    </fieldset>,
  )
  expect(screen.getByRole('checkbox', { name: /Allow paid DeepSeek/ }).matches(':disabled')).toBe(
    true,
  )
  expect(screen.getByText(/USD 0\.319488/)).toBeTruthy()
})

it.each([
  ['unknown', 100],
  ['deepseek-api', 0],
  ['openai-astra', undefined],
  ['deepseek-api', Number.MAX_SAFE_INTEGER + 1],
  ['openai-astra', -1],
] as const)('fails closed with missing support for %s at %s', (lane, ceilingMicros) => {
  const onChange = vi.fn()
  render(
    <ProviderDirectConsent lane={lane} checked onChange={onChange} ceilingMicros={ceilingMicros} />,
  )
  const input = screen.getByRole<HTMLInputElement>('checkbox')
  expect(input.disabled).toBe(true)
  expect(input.checked).toBe(false)
  expect(onChange).not.toHaveBeenCalled()
})
