export interface Toast {
  id: number
  kind: 'info' | 'error'
  text: string
}

export default function Toasts({ items }: { items: Toast[] }) {
  if (items.length === 0) return null
  return (
    <div className="toasts">
      {items.map(x => (
        <div key={x.id} className={'toast ' + x.kind}>
          {x.text}
        </div>
      ))}
    </div>
  )
}
