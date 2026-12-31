import { useLayoutEffect, useState } from 'react'
import type { Context } from './App'
import { forChat, type Receipt, type Scope } from './model'

type Pending = { origin: Scope; receipt: Receipt }

// SQLite commits the whole branch in one transaction. The command reply can
// arrive before its ordered replay. Keep the old view until that replay lands.
export function useBranchNavigation(ctx: Context) {
  const [pending, set] = useState<Pending>()
  useLayoutEffect(() => {
    if (!pending) return
    const { origin, receipt } = pending
    if (
      origin.chat !== ctx.scope.chat ||
      origin.branch !== ctx.scope.branch ||
      origin.project !== ctx.scope.project
    ) {
      set(undefined)
      return
    }
    const chat = ctx.state.chats.find(
      (c) => c.id === receipt.chat && c.branch === receipt.branch && c.project === origin.project,
    )
    if (!chat || chat.revision < receipt.revision) return
    set(undefined)
    ctx.navigate(forChat(chat))
  }, [ctx, pending])
  return {
    opening: !!pending,
    open: (receipt: Receipt) => set({ origin: ctx.scope, receipt }),
  }
}
