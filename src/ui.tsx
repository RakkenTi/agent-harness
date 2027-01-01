import {
  createContext,
  useContext,
  useRef,
  useEffect,
  type ReactNode,
  type ButtonHTMLAttributes,
} from 'react'
import { X } from 'lucide-react'
export function Mark({ size = 22 }: { size?: number }) {
  return (
    <svg
      className="app-mark"
      width={size}
      height={size}
      viewBox="0 0 100 100"
      fill="none"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M44 19H59V81H44Z M78 19H93V81H78Z" fill="currentColor" opacity="0.8" />
      <path d="M6 81L31 19H53L46 34H40L21 81Z" fill="currentColor" opacity="1" />
      <path d="M26 66L32 52H63L70 39H85V46L74 66Z" fill="currentColor" opacity="0.94" />
    </svg>
  )
}
export function Tool({
  label,
  children,
  className = '',
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & { label: string }) {
  return (
    <button
      type="button"
      className={'icon ' + className}
      title={label}
      aria-label={label}
      {...rest}
    >
      {children}
    </button>
  )
}
export const DialogNotice = createContext<ReactNode>(null)
export function Dialog({
  title,
  onClose,
  children,
  wide = false,
  className = '',
  tools,
}: {
  title: string
  tools?: ReactNode
  onClose: () => void
  children: ReactNode
  wide?: boolean
  className?: string
}) {
  const notice = useContext(DialogNotice)
  const ref = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    const node = ref.current
    node?.showModal()
    return () => node?.close()
  }, [])
  return (
    <dialog
      aria-label={title}
      ref={ref}
      className={[wide && 'wide', className].filter(Boolean).join(' ')}
      onCancel={(e) => {
        e.preventDefault()
        onClose()
      }}
      onClick={(e) => {
        if (e.target === ref.current) onClose()
      }}
    >
      <div className="dialog-inner">
        <header>
          <h2 className="grow">{title}</h2>
          {tools}
          <Tool label="Close" onClick={onClose}>
            <X />
          </Tool>
        </header>
        <div className="dialog-content">{children}</div>
        {notice}
      </div>
    </dialog>
  )
}
