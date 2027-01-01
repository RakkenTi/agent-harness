export type CreativeProvider = 'suno' | 'elevenlabs' | 'meshy'
export const creativeAccountEvent = 'creative-account'

// Settings can mount lazily. This one-shot navigation hint carries no account
// data, session id, permissions or action, and never triggers a connection.
let pending: { provider: CreativeProvider; until: number } | undefined
export function requestCreativeAccount(provider: CreativeProvider) {
  pending = { provider, until: Date.now() + 15_000 }
  window.dispatchEvent(new Event(creativeAccountEvent))
}
export function consumeCreativeAccount() {
  const hint = pending
  pending = undefined
  if (hint && hint.until > Date.now()) return hint.provider
}
