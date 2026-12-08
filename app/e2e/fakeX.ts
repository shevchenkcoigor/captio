// A stand-in for X, so the window tests never reach the real API. The test build of the app takes its base URL
// from CAPTIO_E2E_X_URL and, instead of opening a browser, requests the authorize page and follows the redirect.
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http'

const port = 47_815
export const fakeXUrl = `http://127.0.0.1:${port}`
/** A login with this Client ID is refused, as when the user declines it in the browser. */
export const deniedClientId = 'e2e-denied'
/** A login with this Client ID gets access that expires at once and cannot be refreshed. */
export const expiredClientId = 'e2e-expired'
/** A post with this text is refused, with `refusalDetail` as the reason. */
export const refusedText = 'e2e-refused'
export const refusalDetail = 'You are not allowed to create a Tweet with duplicate content.'
/** The ids of a published post: they differ, so a test can tell whether the image went with it. */
export const textPostId = '123'
export const imagePostId = '456'
const mediaId = '789'

function sendJson(response: ServerResponse, body: object, status = 200) {
  response.writeHead(status, { 'content-type': 'application/json' }).end(JSON.stringify(body))
}

async function readBody(request: IncomingMessage) {
  let body = ''
  for await (const chunk of request.setEncoding('utf8')) body += chunk
  return body
}

async function sendMedia(request: IncomingMessage, response: ServerResponse) {
  const body = JSON.parse(await readBody(request)) as { media?: string; media_category?: string }
  if (!body.media || !['tweet_image', 'tweet_gif'].includes(body.media_category ?? '')) {
    sendJson(response, { detail: 'bad upload' }, 400)
    return
  }
  sendJson(response, { data: { id: mediaId } })
}

async function sendPost(request: IncomingMessage, response: ServerResponse) {
  const body = JSON.parse(await readBody(request)) as { text?: string; media?: { media_ids?: string[] } }
  const ids = body.media?.media_ids
  if (body.text === refusedText) {
    sendJson(response, { detail: refusalDetail }, 403)
  } else if ((!body.text && !ids) || (ids && ids.join() !== mediaId)) {
    sendJson(response, { detail: 'bad post' }, 400)
  } else {
    sendJson(response, { data: { id: ids ? imagePostId : textPostId } }, 201)
  }
}

async function sendToken(request: IncomingMessage, response: ServerResponse) {
  const form = new URLSearchParams(await readBody(request))
  const expired = form.get('client_id') === expiredClientId
  if (expired && form.get('grant_type') === 'refresh_token') {
    sendJson(response, { error: 'invalid_grant' }, 400)
    return
  }
  sendJson(response, {
    access_token: 'e2e-access',
    refresh_token: 'e2e-refresh',
    expires_in: expired ? 1 : 7200,
    scope: 'tweet.read tweet.write users.read media.write offline.access',
  })
}

/** Resolves once the server is listening; rejects when the port is taken. */
export function startFakeX(): Promise<Server> {
  const server = createServer((request, response) => {
    const url = new URL(request.url ?? '/', fakeXUrl)
    const route = `${request.method} ${url.pathname}`
    if (route === 'GET /i/oauth2/authorize') {
      const callback = new URL(url.searchParams.get('redirect_uri') ?? '')
      if (url.searchParams.get('client_id') === deniedClientId) {
        callback.searchParams.set('error', 'access_denied')
      } else {
        callback.searchParams.set('code', 'e2e-code')
      }
      callback.searchParams.set('state', url.searchParams.get('state') ?? '')
      response.writeHead(302, { location: callback.href }).end()
    } else if (route === 'POST /2/oauth2/token') {
      void sendToken(request, response)
    } else if (route === 'POST /2/oauth2/revoke') {
      response.writeHead(200).end()
    } else if (route === 'GET /2/users/me') {
      sendJson(response, { data: { id: '1', name: 'E2E', username: 'e2e_user' } })
    } else if (route === 'POST /2/media/upload') {
      void sendMedia(request, response)
    } else if (route === 'POST /2/tweets') {
      void sendPost(request, response)
    } else {
      response.writeHead(404).end()
    }
  })
  return new Promise((resolve, reject) => {
    server.once('error', reject)
    server.listen(port, '127.0.0.1', () => resolve(server))
  })
}
