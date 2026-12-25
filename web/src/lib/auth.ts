// API key used by both the REST and the WebSocket clients

const STORAGE_KEY = 'clmm-api-key'

export const getApiKey = () => sessionStorage.getItem(STORAGE_KEY) ?? ''

/** Whether it can be a key or a JWT. WebSockets throw with other characters. */
export const isValidKey = (key: string) => /^[\w.-]*$/.test(key)

export function setApiKey(key: string) {
  if (key) {
    sessionStorage.setItem(STORAGE_KEY, key)
  } else {
    sessionStorage.removeItem(STORAGE_KEY)
  }
}
