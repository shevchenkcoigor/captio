// A stand-in for Pinterest, so the window tests never reach the real API. The test build of the app takes its base
// URL from CAPTIO_E2E_PINTEREST_URL and, instead of opening a browser, requests the authorize page and follows the
// redirect.
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http'

const port = 47_816
export const fakePinterestUrl = `http://127.0.0.1:${port}`
/** A login with this App ID is refused, as when the user declines it in the browser. */
export const deniedAppId = 'e2e-denied'
/** A login with this App ID gets access that expires at once and cannot be refreshed. */
export const expiredAppId = 'e2e-expired'

function sendJson(response: ServerResponse, body: object, status = 200) {
  response.writeHead(status, { 'content-type': 'application/json' }).end(JSON.stringify(body))
}

function sendRedirect(url: URL, response: ServerResponse) {
  const query = url.searchParams
  const required = ['client_id', 'redirect_uri', 'scope', 'state']
  if (query.get('response_type') !== 'code' || !required.every((name) => query.get(name))) {
    response.writeHead(400).end()
    return
  }
  const callback = new URL(query.get('redirect_uri') ?? '')
  if (query.get('client_id') === deniedAppId) {
    callback.searchParams.set('error', 'access_denied')
  } else {
    callback.searchParams.set('code', 'e2e-code')
  }
  callback.searchParams.set('state', query.get('state') ?? '')
  response.writeHead(302, { location: callback.href }).end()
}

async function sendToken(request: IncomingMessage, response: ServerResponse) {
  let body = ''
  for await (const chunk of request.setEncoding('utf8')) body += chunk
  const form = new URLSearchParams(body)
  const [scheme, encoded = ''] = (request.headers.authorization ?? '').split(' ')
  const [appId, secret] = Buffer.from(encoded, 'base64').toString().split(':')
  // the app is named only in the header, as at Pinterest
  if (scheme !== 'Basic' || !appId || !secret || form.has('client_id') || form.has('client_secret')) {
    sendJson(response, { code: 2, message: 'Authentication failed.' }, 401)
    return
  }
  const expired = appId === expiredAppId
  if (expired && form.get('grant_type') === 'refresh_token') {
    sendJson(response, { code: 283, message: 'Invalid refresh token.' }, 400)
    return
  }
  sendJson(response, {
    access_token: 'e2e-access',
    refresh_token: 'e2e-refresh',
    expires_in: expired ? 1 : 2_592_000,
    token_type: 'bearer',
  })
}

/** Resolves once the server is listening; rejects when the port is taken. */
export function startFakePinterest(): Promise<Server> {
  const server = createServer((request, response) => {
    const url = new URL(request.url ?? '/', fakePinterestUrl)
    const route = `${request.method} ${url.pathname}`
    if (route === 'GET /oauth/') {
      sendRedirect(url, response)
    } else if (route === 'POST /v5/oauth/token') {
      void sendToken(request, response)
    } else if (route === 'GET /v5/user_account') {
      sendJson(response, { username: 'e2e_pinner' })
    } else {
      response.writeHead(404).end()
    }
  })
  return new Promise((resolve, reject) => {
    server.once('error', reject)
    server.listen(port, '127.0.0.1', () => resolve(server))
  })
}
