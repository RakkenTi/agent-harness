import { useLayoutEffect, useRef, useState } from 'react'
import { keep, remember } from './model'
type Entry = { id: string; role?: string; text: string }

// Restore a concrete message and its pixel offset even when the font, window,
// or measured row heights have changed since the reader left the chat.
type Anchor = { id: string; offset: number }
const bottom: Anchor = { id: '', offset: 0 }
const batch = 56
const buffer = 12
function interval(length: number, index: number) {
  const start = Math.max(0, Math.min(index - Math.floor(batch / 2), length - batch))
  return { start, end: Math.min(length, start + batch) }
}
export function useHistoryWindow<T extends Entry>(messages: T[], chat: string) {
  const ref = useRef<HTMLDivElement>(null)
  const key = 'anchor.' + chat
  const [saved] = useState(() => remember<Anchor>(key, bottom))
  const anchor = useRef(saved)
  const heights = useRef(new Map<string, number>())
  const initial = () => {
    const i = messages.findIndex((m) => m.id === saved.id)
    return interval(messages.length, i < 0 ? messages.length : i)
  }
  const [range, setRange] = useState(initial)
  const [jump, button] = useState(Boolean(saved.id))
  const lastSize = useRef({ height: 0, total: 0 })
  const mounting = useRef(true)
  const intent = useRef(0)
  useLayoutEffect(() => {
    // On first show WebView2 can restore a scroll offset after layout and
    // autofocus. Treat it as layout until the workspace has actually painted.
    const box = ref.current!
    let frame = 0
    function ready() {
      mounting.current = false
      intent.current = performance.now() + 1500
    }
    const paint = requestAnimationFrame(() => {
      frame = requestAnimationFrame(() => {
        if (mounting.current && !anchor.current.id) box.scrollTop = box.scrollHeight
        mounting.current = false
      })
    })
    box.addEventListener('pointerdown', ready)
    box.addEventListener('wheel', ready)
    box.addEventListener('keydown', ready)
    return () => {
      cancelAnimationFrame(paint)
      cancelAnimationFrame(frame)
      box.removeEventListener('pointerdown', ready)
      box.removeEventListener('wheel', ready)
      box.removeEventListener('keydown', ready)
    }
  }, [])
  const follow = !anchor.current.id
  const { start, end } = follow ? interval(messages.length, messages.length) : range
  const rows = messages.slice(start, end)
  const estimate = (m: Entry) =>
    heights.current.get(m.id) ??
    (m.role === 'user' ? 96 : 80) + Math.min(2000, Math.floor(m.text.length / 80) * 24)
  const sum = (a: number, b: number) => {
    let total = 0
    for (let i = a; i < b; i++) total += estimate(messages[i])
    return total
  }
  const top = sum(0, start)
  const tail = sum(end, messages.length)
  const elements = () =>
    Array.from(ref.current!.querySelectorAll<HTMLElement>('article[data-message]'))
  const selected = () =>
    Boolean(
      document.getSelection()?.toString() &&
      ref.current?.contains(document.getSelection()?.anchorNode ?? null),
    )
  function record(value: Anchor) {
    anchor.current = value
    keep(key, value)
    button(!!value.id)
  }
  function latest() {
    intent.current = 0
    record(bottom)
    setRange(interval(messages.length, messages.length))
    if (ref.current) ref.current.scrollTop = ref.current.scrollHeight
  }
  function track() {
    const box = ref.current
    if (!box || mounting.current || selected()) return
    if (
      follow &&
      (performance.now() > intent.current ||
        lastSize.current.height !== box.clientHeight ||
        lastSize.current.total !== box.scrollHeight)
    ) {
      if (box.scrollHeight - box.clientHeight - box.scrollTop < 1) return
      box.scrollTop = box.scrollHeight
      return
    }
    if (box.scrollHeight - box.clientHeight - box.scrollTop < 36 && end === messages.length) {
      record(bottom)
      return
    }
    if (performance.now() < intent.current) intent.current = performance.now() + 1500
    const y = box.getBoundingClientRect().top
    const items = elements()
    const row = items.findIndex((el) => el.getBoundingClientRect().bottom > y)
    let i = start + row
    if (row < 0 || items[row].getBoundingClientRect().top > y + box.clientHeight) {
      // A scrollbar thumb jump can land outside the mounted region.
      let pos = box.scrollTop
      i = 0
      while (i + 1 < messages.length && pos >= estimate(messages[i])) pos -= estimate(messages[i++])
      if (!messages[i]) return
      record({ id: messages[i].id, offset: -pos })
    } else {
      record({
        id: items[row].dataset.message!,
        offset: items[row].getBoundingClientRect().top - y,
      })
    }
    if (
      (i - start < buffer && start > 0) ||
      (end - i < buffer && end < messages.length) ||
      range.start !== start
    ) {
      setRange(interval(messages.length, i))
    }
  }
  useLayoutEffect(() => {
    const box = ref.current!
    function align() {
      if (selected()) return
      lastSize.current = { height: box.clientHeight, total: box.scrollHeight }
      const items = elements()
      for (const el of items)
        heights.current.set(el.dataset.message!, el.getBoundingClientRect().height)
      const at = anchor.current
      if (!at.id) {
        box.scrollTop = box.scrollHeight
        return
      }
      const el = items.find((item) => item.dataset.message === at.id)
      if (el) {
        const diff = el.getBoundingClientRect().top - box.getBoundingClientRect().top - at.offset
        if (Math.abs(diff) > 0.75) box.scrollTop += diff
      } else if (!messages.some((m) => m.id === at.id)) latest()
    }
    align()
    if (typeof ResizeObserver === 'undefined') return
    const size = new ResizeObserver(align)
    size.observe(box)
    for (const item of elements()) size.observe(item)
    return () => size.disconnect()
  })
  return { ref, top, tail, rows, jump, track, latest }
}
