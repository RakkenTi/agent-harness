// @vitest-environment jsdom
import React from 'react'
import { it, expect, vi, afterEach } from 'vitest'
import { render, screen, fireEvent, cleanup } from '@testing-library/react'
import { StrategyPicker } from '../src/StrategyPicker'
import { draftChoices } from '../src/composerState'
import { emptyDraft } from '../src/model'
afterEach(cleanup)

it('gates Fast iteration on runtime support and preserves user limits and overrides', () => {
  const patch=vi.fn()
  const options=draftChoices(emptyDraft(),true,1)
  const {rerender}=render(<StrategyPicker options={options} patch={patch} limit={3}/>)
  expect((screen.getByRole('option',{name:'Fast iteration'}) as HTMLOptionElement).disabled).toBe(true)
  rerender(<StrategyPicker options={options} patch={patch} limit={3} ultra />)
  fireEvent.change(screen.getByLabelText('Execution strategy'),{target:{value:'fast'}})
  expect(patch).toHaveBeenCalledWith({strategy:'fast'})
  const next=draftChoices({...emptyDraft(),permission:1,options:{...options,strategy:'fast',astra:'persistent'}},true,1)
  rerender(<StrategyPicker options={next} patch={patch} limit={3} ultra />)
  expect(screen.getByText(/Up to 3 parallel workers/).textContent).toContain('Manual Astra')
  expect(next.astra).toBe('persistent')
})
it('custom strategy cannot ask the scheduler for an unbounded team',()=>{
  const patch=vi.fn()
  const options=draftChoices(emptyDraft(),true)
  render(<StrategyPicker options={{...options,strategy:'custom'}} patch={patch} limit={2}/>)
  fireEvent.change(screen.getByLabelText('Parallel workers'),{target:{value:'100'}})
  expect(patch).toHaveBeenCalledWith({strategySlots:32})
})
