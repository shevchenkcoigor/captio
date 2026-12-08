import { useRef, useState } from 'react'
import { xOpenPost, xPostHasLink, xPublish, xStatus, type XPost } from '../lib/api'
import { addFailure, earlierErrors, imageRefusal, imageTypes, listedPrice, type Failures } from '../lib/post'
import { button } from './styles'

interface Image {
  name: string
  dataUrl: string
}

/** The draft can be edited only in `edit`. */
type Step =
  | { name: 'edit' | 'checking' | 'publishing' }
  | { name: 'confirm'; username: string | null; connectionId: string | null; price: string }

function readDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    // `readAsDataURL` always gives a string.
    reader.onload = () => resolve(reader.result as string)
    reader.onerror = () => reject(reader.error)
    reader.readAsDataURL(file)
  })
}

interface Props {
  /** False while another page is shown; this one stays mounted to keep the draft. */
  active: boolean
  /** A failed publish may have removed the access to X. */
  onPublishFailed?: () => void
}

export function PublishPage({ active, onPublishFailed }: Props) {
  const [text, setText] = useState('')
  const [image, setImage] = useState<Image | null>(null)
  const [reading, setReading] = useState(false)
  const [fileError, setFileError] = useState('')
  const [step, setStep] = useState<Step>({ name: 'edit' })
  const [post, setPost] = useState<XPost | null>(null)
  const [error, setError] = useState('')
  const [failures, setFailures] = useState<Failures | null>(null)
  const fileInput = useRef<HTMLInputElement>(null)
  // How many times a file was chosen or removed; a read that began before the latest one is out of date.
  const choices = useRef(0)
  const report = (reason: unknown) => setError(String(reason))

  // The account can be changed on another page, so a confirmation does not outlive leaving this one.
  if (!active && step.name === 'confirm') setStep({ name: 'edit' })

  /** Empties the file input, so that choosing the same file again is noticed. */
  function resetFileInput() {
    if (fileInput.current) fileInput.current.value = ''
  }

  async function chooseImage(file: File | undefined) {
    choices.current += 1
    const choice = choices.current
    setImage(null)
    setReading(false)
    setFileError('')
    if (!file) {
      resetFileInput()
      return
    }
    const refusal = imageRefusal(file)
    if (refusal) {
      setFileError(`${file.name}: ${refusal}`)
      resetFileInput()
      return
    }
    setReading(true)
    try {
      const dataUrl = await readDataUrl(file)
      if (choice !== choices.current) return
      setImage({ name: file.name, dataUrl })
    } catch {
      if (choice !== choices.current) return
      setFileError(`${file.name}: не удалось прочитать файл.`)
      resetFileInput()
    }
    setReading(false)
  }

  /** Collects what the confirmation shows; publishes nothing. */
  async function askToConfirm() {
    setStep({ name: 'checking' })
    setError('')
    setPost(null)
    try {
      const [status, hasLink] = await Promise.all([xStatus(), xPostHasLink(text)])
      if (status.connected) {
        const { username, connectionId } = status
        setStep({ name: 'confirm', username, connectionId, price: listedPrice(hasLink) })
        return
      }
      setError('X не подключён. Подключите аккаунт на странице «Аккаунты».')
    } catch (reason) {
      report(reason)
    }
    setStep({ name: 'edit' })
  }

  const draft = { text, image: image?.dataUrl ?? null }
  const earlier = earlierErrors(failures, draft)

  async function publish(connectionId: string | null) {
    setStep({ name: 'publishing' })
    try {
      // The data URL is `data:<type>;base64,<bytes>`.
      const base64 = image ? image.dataUrl.slice(image.dataUrl.indexOf(',') + 1) : null
      setPost(await xPublish(text, base64, connectionId))
      setFailures(null)
      setText('')
      void chooseImage(undefined)
    } catch (reason) {
      report(reason)
      setFailures(addFailure(failures, draft, String(reason)))
      onPublishFailed?.()
    }
    setStep({ name: 'edit' })
  }

  const empty = !text.trim() && !image

  return (
    <>
      <h1 className="text-xl font-semibold">Публикация</h1>
      <fieldset className="my-2 flex max-w-xl flex-col items-start gap-3" disabled={step.name !== 'edit'}>
        <label className="flex w-full flex-col">
          Текст
          <textarea
            className="rounded border px-2 py-1 disabled:opacity-50"
            name="text"
            rows={6}
            value={text}
            onChange={(event) => setText(event.target.value)}
          />
        </label>
        <label className="flex flex-col">
          Изображение (JPG, PNG, WEBP или GIF, до 5 МБ)
          <input
            ref={fileInput}
            type="file"
            name="image"
            accept={imageTypes.join(',')}
            onChange={(event) => void chooseImage(event.target.files?.[0])}
          />
        </label>
        {fileError && <p role="alert">{fileError}</p>}
        {image && (
          <div className="flex flex-col items-start gap-2">
            <img className="max-h-64 max-w-full rounded border" src={image.dataUrl} alt={image.name} />
            <button className={button} onClick={() => void chooseImage(undefined)}>
              Убрать изображение
            </button>
          </div>
        )}
        <button className={button} disabled={empty || reading} onClick={() => void askToConfirm()}>
          Опубликовать
        </button>
      </fieldset>
      {step.name === 'confirm' && (
        <div className="max-w-xl rounded border p-3" role="group" aria-label="Подтверждение публикации">
          <p>
            {step.username ? `Опубликовать в X от имени @${step.username}?` : 'Опубликовать в подключённый аккаунт X?'}
          </p>
          <p>Пост увидят все. Цена по прайсу X: {step.price}.</p>
          {earlier.length > 0 && (
            <div className="mt-2 border-l-4 border-amber-500 pl-2" role="alert">
              <p>
                Этот черновик уже отправляли, и попытка закончилась ошибкой. Если пост всё же вышел, повторная
                отправка создаст дубликат и спишет деньги ещё раз.
              </p>
              {earlier.map((message) => (
                <p key={message}>{message}</p>
              ))}
            </div>
          )}
          <div className="mt-2 flex gap-2">
            <button className={button} onClick={() => void publish(step.connectionId)}>
              Да, опубликовать
            </button>
            <button className={button} onClick={() => setStep({ name: 'edit' })}>
              Не публиковать
            </button>
          </div>
        </div>
      )}
      {step.name === 'publishing' && <p role="status">Публикуем…</p>}
      {error && <p role="alert">{error}</p>}
      {post && (
        <div className="flex flex-col items-start gap-2">
          <p role="status">Пост опубликован.</p>
          <code className="select-all">{post.url}</code>
          <button
            className={button}
            onClick={() => {
              setError('')
              xOpenPost(post.id).catch(report)
            }}
          >
            Открыть пост
          </button>
        </div>
      )}
    </>
  )
}
