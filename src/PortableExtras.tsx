import { lazy, Suspense, useState } from 'react'
import { Plus } from 'lucide-react'
import { Dialog } from './ui'
import { ComposerUtilities } from './ComposerUtilities'
import { StudioFeedback } from './StudioFeedback'
const PortableLibrary = lazy(() =>
  import('./Library').then((m) => ({ default: m.PortableLibrary })),
)
const ChatTools = lazy(() => import('./Addons').then((m) => ({ default: m.ChatTools })))

export function PortableExtras({
  project,
  chat,
  draft,
  append,
}: {
  project?: string
  chat?: string
  draft: string
  append: (text: string) => void
}) {
  const [open, show] = useState(false)
  const [page, select] = useState<'feedback' | 'tools' | 'library' | 'utilities'>('feedback')
  const [error, fail] = useState('')
  function insert(body: string) {
    const next = draft ? draft + '\n\n' + body : body
    if (new TextEncoder().encode(next).length > 16384) {
      fail('Shorten the draft to fit 16 KiB.')
      return
    }
    append(next)
    close()
  }
  function close() {
    show(false)
    select('feedback')
    fail('')
  }
  return (
    <>
      <button
        aria-label="Local tools and feedback"
        title={project && chat ? 'Skills, prompts, local tools and feedback' : 'Local tools and feedback'}
        aria-haspopup="dialog"
        onClick={() => show(true)}
      >
        <Plus />
      </button>
      {open && (
        <Dialog title="Local tools and feedback" onClose={close}>
          <div className="actions">
            <button type="button" aria-pressed={page==='utilities'} onClick={()=>{select('utilities');fail('')}}>Browser and voice input</button>
            {!project && <button type="button" aria-pressed={page==='feedback'} onClick={()=>{select('feedback');fail('')}}>Studio feedback</button>}
          </div>
          {project && (
            <div className="actions">
              <button
                aria-pressed={page === 'feedback'}
                onClick={() => {
                  select('feedback')
                  fail('')
                }}
              >
                Studio feedback
              </button>
              <button
                aria-pressed={page === 'tools'}
                title="Granted tools and extension drafts"
                onClick={() => {
                  select('tools')
                  fail('')
                }}
              >
                Granted tools
              </button>
              {chat && (
                <button
                  aria-pressed={page === 'library'}
                  onClick={() => {
                    select('library')
                    fail('')
                  }}
                >
                  Skills and prompts
                </button>
              )}
            </div>
          )}
          {page === 'utilities' ? (
            <ComposerUtilities key={JSON.stringify([project,chat])} insert={insert}/>
          ) : page === 'library' && project && chat ? (
            <Suspense fallback={<p>Opening the library…</p>}>
              <PortableLibrary {...{ project, chat, draft, insert }} />
            </Suspense>
          ) : page === 'tools' && project ? (
            <Suspense fallback={<p>Opening local tools…</p>}>
              <ChatTools
                key={JSON.stringify([project, chat])}
                project={project}
                target={{ draftStamp: draft, insert }}
              />
            </Suspense>
          ) : (
            <section className="studio-feedback stack">
              <StudioFeedback
                key={JSON.stringify([project, chat])}
                maxBytes={Math.max(0, 16384 - new TextEncoder().encode(draft).length - (draft ? 2 : 0))}
                recipient="this draft"
                onAdd={insert}
              />
            </section>
          )}
          {error && <p role="alert">{error}</p>}
        </Dialog>
      )}
    </>
  )
}
