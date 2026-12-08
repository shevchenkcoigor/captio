import { expect, test } from 'vitest'
import { addFailure, earlierErrors, imageRefusal, listedPrice } from './post'

const limit = 5 * 1024 * 1024

test.each(['image/jpeg', 'image/png', 'image/webp', 'image/gif'])('accepts %s up to 5 MB', (type) => {
  expect(imageRefusal({ type, size: limit })).toBeNull()
})

test.each(['image/svg+xml', 'image/heic', 'video/mp4', ''])('refuses the type "%s"', (type) => {
  expect(imageRefusal({ type, size: 1 })).toBe('Подходят только JPG, PNG, WEBP и GIF.')
})

test('refuses a file over 5 MB', () => {
  expect(imageRefusal({ type: 'image/png', size: limit + 1 })).toBe('Файл больше 5 МБ.')
})

test('lists a higher price for a post with a link', () => {
  expect(listedPrice(false)).toBe('$0.015')
  expect(listedPrice(true)).toBe('$0.20')
})

test('remembers every different error of one draft, and none for another', () => {
  const draft = { text: 'привет', image: null }
  const once = addFailure(null, draft, 'первая')
  const twice = addFailure(addFailure(once, draft, 'вторая'), draft, 'первая')
  expect(earlierErrors(twice, { text: ' привет\n', image: null })).toEqual(['первая', 'вторая'])
  expect(earlierErrors(twice, { text: 'пока', image: null })).toEqual([])
  expect(earlierErrors(twice, { text: 'привет', image: 'data:image/png;base64,cG5n' })).toEqual([])
  expect(addFailure(twice, { text: 'пока', image: null }, 'третья').errors).toEqual(['третья'])
})
