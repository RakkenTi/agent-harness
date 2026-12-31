import { useLayoutEffect, useRef } from 'react'

// The attachment and routing menus cover the rest of the composer. Keep Tab
// inside the visible controls, including overrides disclosed after opening.
export function useComposerMenu(panel: string, setPanel: (name: string) => void) {
  const ref = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    const menu = ref.current
    if (!panel || !menu) return
    const stops = () =>
      Array.from(
        menu.querySelectorAll<HTMLElement>(
          'button, input, select, summary, textarea, [tabindex="0"]',
        ),
      ).filter(
        (el) => !el.matches(':disabled') && !el.closest('details:not([open]) > :not(summary)'),
      )
    const cycle = (e: KeyboardEvent) => {
      if (e.key !== 'Tab') return
      const entries = stops()
      const first = entries[0]
      const last = entries.at(-1)
      if (e.target !== (e.shiftKey ? first : last)) return
      e.preventDefault()
      const next = e.shiftKey ? last : first
      next?.focus()
    }
    const external = (e: FocusEvent) => {
      if (e.target instanceof Node && !menu.contains(e.target)) setPanel('')
    }
    stops()[0]?.focus({ preventScroll: true })
    menu.addEventListener('keydown', cycle)
    document.addEventListener('focusin', external)
    return () => {
      menu.removeEventListener('keydown', cycle)
      document.removeEventListener('focusin', external)
    }
  }, [panel, setPanel])
  return ref
}
