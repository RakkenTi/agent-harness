import { emptyDraft, errorText, type Chip, type Draft, type Scope } from './model'

type Pending = {
  at: Scope
  draft: Draft
  sending: boolean
  timer?: ReturnType<typeof setTimeout>
  write?: Promise<void>
}

// Every edit has its own entry. Only the currently mapped entry can acknowledge
// a save. A send consumes the previous revision and advances surviving edits.
export class DraftQueue {
  private readonly attaching = new Map<string, { at: Scope; draft: Draft; count: number }>()
  private readonly pending = new Map<string, Pending>()
  constructor(
    private readonly write: (at: Scope, draft: Draft) => Promise<unknown>,
    private readonly publish: (chat: string, draft: Draft) => void,
    private readonly report: (error: string) => void,
  ) {}

  get size() {
    return this.pending.size + this.attaching.size
  }
  sending(chat: string) {
    return !!this.pending.get(chat)?.sending
  }

  private publishDraft(at: Scope, draft: Draft) {
    const batch = this.attaching.get(at.chat)
    if (batch) {
      batch.at = at
      batch.draft = draft
    }
    this.publish(at.chat, draft)
  }

  // File imports can finish after the composer unmounts. Keep the current edit
  // for that specific chat and branch until its last attachment has settled.
  async attach(at: Scope, draft: Draft, files: Promise<Chip[]>) {
    const batch = this.attaching.get(at.chat) ?? {
      at,
      draft: this.pending.get(at.chat)?.draft ?? draft,
      count: 0,
    }
    this.attaching.set(at.chat, batch)
    batch.count++
    try {
      const added = await files
      if (!added.length) return
      const base = batch.draft
      this.cache(batch.at, {
        ...base,
        attachments: [...base.attachments, ...added],
        stamp: Math.max(Date.now(), base.stamp + 1),
      })
    } finally {
      if (!--batch.count) this.attaching.delete(at.chat)
    }
  }

  cache(at: Scope, draft: Draft) {
    const last = this.pending.get(at.chat)
    if (last && last.draft.stamp > draft.stamp) return
    clearTimeout(last?.timer)
    const item = { at, draft, sending: !!last?.sending }
    this.pending.set(at.chat, item)
    this.publishDraft(at, draft)
    if (!item.sending) this.schedule(item)
  }

  private schedule(item: Pending) {
    item.timer = setTimeout(() => {
      void this.persist(item).catch((e) => {
        if (this.pending.get(item.at.chat) === item)
          this.report('Draft is only in this window. ' + errorText(e))
      })
    }, 120)
  }

  private persist(item: Pending): Promise<void> {
    if (this.pending.get(item.at.chat) !== item) return Promise.resolve()
    if (item.write) return item.write
    clearTimeout(item.timer)
    item.write = this.write(item.at, item.draft)
      .then(() => {
        if (this.pending.get(item.at.chat) === item) this.pending.delete(item.at.chat)
      })
      .finally(() => {
        item.write = undefined
      })
    return item.write
  }

  async flush(project?: string, chat?: string) {
    // New input may arrive while the first save is still waiting on SQLite.
    for (;;) {
      if (
        [...this.attaching.values()].some(
          (item) => (!project || item.at.project === project) && (!chat || item.at.chat === chat),
        )
      )
        throw Error('Waiting for attachments to finish importing.')
      const list = [...this.pending.values()].filter(
        (item) => (!project || item.at.project === project) && (!chat || item.at.chat === chat),
      )
      if (!list.length) return
      if (list.some((item) => item.sending))
        throw Error('Still saving a request. Try again in a moment.')
      await Promise.all(list.map((item) => this.persist(item)))
    }
  }

  async send<T extends { revision: number }>(
    at: Scope,
    draft: Draft,
    dispatch: () => Promise<T>,
  ): Promise<T> {
    const chat = at.chat
    if (this.attaching.has(chat)) throw Error('Waiting for attachments to finish importing.')
    const prior = this.pending.get(chat)
    if (prior?.sending) throw Error('Already saving a request for this chat.')
    if (prior && prior.draft.stamp > draft.stamp)
      throw Error('The draft changed. Check it and send again.')
    clearTimeout(prior?.timer)
    const submitted = { at, draft, sending: true }
    this.pending.set(chat, submitted)
    this.publishDraft(at, draft)
    let receipt: T | undefined
    try {
      receipt = await dispatch()
      return receipt
    } finally {
      const current = this.pending.get(chat)!
      if (receipt && current === submitted) {
        this.pending.delete(chat)
        this.publishDraft({ ...at, expected: receipt.revision }, emptyDraft())
      } else {
        if (receipt) {
          current.at = { ...at, expected: receipt.revision }
          if (current.draft.text === draft.text) {
            // A late paste or drop belongs to the following request.
            const attachments = current.draft.attachments.filter(
              (chip) => !draft.attachments.includes(chip),
            )
            current.draft = {
              ...emptyDraft(),
              attachments,
              options: current.draft.options,
              permission: current.draft.permission,
              stamp: current.draft.stamp + 1,
            }
          }
        }
        current.sending = false
        this.publishDraft(current.at, current.draft)
        this.schedule(current)
      }
    }
  }
}
