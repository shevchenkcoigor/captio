// What the publish page knows about a post before it is sent. Rust checks the image again.

export const imageTypes: readonly string[] = ['image/jpeg', 'image/png', 'image/webp', 'image/gif']

const maxImageBytes = 5 * 1024 * 1024

/** Why the file cannot be attached to a post, or null when it can. */
export function imageRefusal(file: { type: string; size: number }): string | null {
  if (!imageTypes.includes(file.type)) return 'Подходят только JPG, PNG, WEBP и GIF.'
  if (file.size > maxImageBytes) return 'Файл больше 5 МБ.'
  return null
}

/** The price X lists for publishing one post. */
export function listedPrice(hasLink: boolean): string {
  return hasLink ? '$0.20' : '$0.015'
}

export interface Draft {
  text: string
  image: string | null
}

/** The errors that publishing one draft has ended with. */
export interface Failures {
  draft: Draft
  errors: readonly string[]
}

/** What earlier attempts to publish this very draft ended with. Spaces around the text do not make it another. */
export function earlierErrors(failures: Failures | null, draft: Draft): readonly string[] {
  if (!failures) return []
  const same = failures.draft.text.trim() === draft.text.trim() && failures.draft.image === draft.image
  return same ? failures.errors : []
}

/** Keeps every different error: a later one does not tell whether an earlier attempt has published. */
export function addFailure(failures: Failures | null, draft: Draft, error: string): Failures {
  const earlier = earlierErrors(failures, draft)
  return { draft, errors: earlier.includes(error) ? earlier : [...earlier, error] }
}
