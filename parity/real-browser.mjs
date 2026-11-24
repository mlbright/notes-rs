// Drives one headless Chromium over the DevTools protocol through a list of
// actions and prints, after each, what the page then holds: its URL, title
// and DOM, the console errors and dialogs it raised, and the session cookie.
// Used by parity/real-browser, which runs it once per side. No dependencies:
// Node's built-in WebSocket.
//
// Usage: node parity/real-browser.mjs WS_ENDPOINT ACTIONS_JSON_FILE OUTPUT_JSON_FILE
//
// Actions: {goto: path}, {click: selector}, {point: [x, y]} (a click at a
// position), {type: [selector, text]}, {files: [selector, [paths]]},
// {select: [selector, value]} (the value set and `change` fired, as a choice
// from the list would), {press: key} (Enter), {wait: ms}; any may carry
// `expect`, an expression
// that must then be true in the page. Clicks and
// typing are real input events at the element's position, so Turbo and
// Stimulus see what a person's browser would send. Dialogs (Turbo's
// data-turbo-confirm) are accepted and recorded.

import { readFileSync, writeFileSync } from "node:fs"

const [endpoint, actionsFile, outputFile] = process.argv.slice(2)
const { origin, user_agent: userAgent, actions } = JSON.parse(readFileSync(actionsFile, "utf8"))

const ws = new WebSocket(endpoint)
let nextId = 0
const pending = new Map()
const listeners = []
ws.onmessage = (event) => {
  const message = JSON.parse(event.data)
  if (message.id && pending.has(message.id)) {
    const { resolve, reject } = pending.get(message.id)
    pending.delete(message.id)
    message.error ? reject(new Error(`${message.error.message} ${message.error.data || ""}`)) : resolve(message.result)
  } else {
    for (const listener of listeners) listener(message)
  }
}
await new Promise((resolve, reject) => { ws.onopen = resolve; ws.onerror = reject })

let session
const send = (method, params = {}) => new Promise((resolve, reject) => {
  const id = ++nextId
  pending.set(id, { resolve, reject })
  ws.send(JSON.stringify({ id, method, params, sessionId: session }))
})
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))

const { targetId } = await send("Target.createTarget", { url: "about:blank" })
session = (await send("Target.attachToTarget", { targetId, flatten: true })).sessionId

let errors = []
let dialogs = []
listeners.push((message) => {
  if (message.sessionId !== session) return
  const { method, params } = message
  if (method === "Runtime.exceptionThrown") {
    errors.push(`exception: ${params.exceptionDetails.exception?.description?.split("\n")[0] || params.exceptionDetails.text}`)
  } else if (method === "Runtime.consoleAPICalled" && (params.type === "error" || params.type === "assert")) {
    errors.push(`console.${params.type}: ${params.args.map((a) => a.value ?? a.description ?? "").join(" ")}`)
  } else if (method === "Log.entryAdded" && params.entry.level === "error") {
    errors.push(`log: ${params.entry.text}`)
  } else if (method === "Page.javascriptDialogOpening") {
    dialogs.push(`${params.type}: ${params.message}`)
    send("Page.handleJavaScriptDialog", { accept: true }).catch(() => {})
  }
})
await send("Page.enable")
await send("Runtime.enable")
await send("Log.enable")
await send("Network.enable")
await send("DOM.enable")
await send("Network.setUserAgentOverride", { userAgent })
await send("Emulation.setDeviceMetricsOverride", { width: 1280, height: 900, deviceScaleFactor: 1, mobile: false })

// Waits until the page has settled: loaded, nothing busy (Turbo marks the
// document and submitting forms aria-busy, and shows a progress bar), and no
// DOM change for 300 ms. A navigation destroys the context; try again.
const SETTLED = `new Promise((resolve) => {
  let timer
  const ready = () => document.readyState === "complete" && !document.querySelector("[aria-busy]") && !document.querySelector(".turbo-progress-bar")
  const check = () => ready() ? (observer.disconnect(), resolve(true)) : (timer = setTimeout(check, 100))
  const observer = new MutationObserver(() => { clearTimeout(timer); timer = setTimeout(check, 300) })
  observer.observe(document, { subtree: true, childList: true, attributes: true, characterData: true })
  timer = setTimeout(check, 300)
})`
async function settle() {
  const deadline = Date.now() + 20000
  while (Date.now() < deadline) {
    try {
      const result = await send("Runtime.evaluate", { expression: SETTLED, awaitPromise: true, timeout: 15000 })
      if (result.result?.value === true) return
    } catch (error) {
      // The page navigated while we waited.
    }
    await sleep(100)
  }
  throw new Error("the page did not settle")
}

async function evaluate(expression) {
  const result = await send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true })
  if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description || result.exceptionDetails.text)
  return result.result.value
}

async function center(selector) {
  const box = await evaluate(`(() => {
    const el = document.querySelector(${JSON.stringify(selector)})
    if (!el) return null
    el.scrollIntoView({ block: "center", inline: "center" })
    const r = el.getBoundingClientRect()
    return { x: r.left + r.width / 2, y: r.top + r.height / 2 }
  })()`)
  if (!box) throw new Error(`no element matches ${selector}`)
  return box
}

async function click(selector) {
  const { x, y } = await center(selector)
  await send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y })
  await send("Input.dispatchMouseEvent", { type: "mousePressed", x, y, button: "left", clickCount: 1 })
  await send("Input.dispatchMouseEvent", { type: "mouseReleased", x, y, button: "left", clickCount: 1 })
}

async function run(action) {
  if (action.goto !== undefined) {
    await send("Page.navigate", { url: origin + action.goto })
  } else if (action.click !== undefined) {
    await click(action.click)
  } else if (action.point !== undefined) {
    const [x, y] = action.point
    await send("Input.dispatchMouseEvent", { type: "mousePressed", x, y, button: "left", clickCount: 1 })
    await send("Input.dispatchMouseEvent", { type: "mouseReleased", x, y, button: "left", clickCount: 1 })
  } else if (action.type !== undefined) {
    const [selector, text] = action.type
    await click(selector)
    await evaluate(`(() => { const el = document.activeElement; if (el && "value" in el) { el.select?.() } })()`)
    await send("Input.insertText", { text })
  } else if (action.press !== undefined) {
    const key = action.press
    const code = key === "Enter" ? 13 : 0
    await send("Input.dispatchKeyEvent", { type: "keyDown", key, code: key, windowsVirtualKeyCode: code, text: key === "Enter" ? "\r" : undefined })
    await send("Input.dispatchKeyEvent", { type: "keyUp", key, code: key, windowsVirtualKeyCode: code })
  } else if (action.files !== undefined) {
    const [selector, paths] = action.files
    const { root } = await send("DOM.getDocument", { depth: 0 })
    const { nodeId } = await send("DOM.querySelector", { nodeId: root.nodeId, selector })
    if (!nodeId) throw new Error(`no element matches ${selector}`)
    await send("DOM.setFileInputFiles", { nodeId, files: paths })
  } else if (action.select !== undefined) {
    const [selector, value] = action.select
    await center(selector)
    await evaluate(`(() => {
      const el = document.querySelector(${JSON.stringify(selector)})
      el.focus()
      el.value = ${JSON.stringify(value)}
      el.dispatchEvent(new Event("input", { bubbles: true }))
      el.dispatchEvent(new Event("change", { bubbles: true }))
    })()`)
  } else if (action.wait !== undefined) {
    await sleep(action.wait)
  } else {
    throw new Error(`unknown action ${JSON.stringify(action)}`)
  }
}

const results = []
for (const action of actions) {
  errors = []
  dialogs = []
  let failure = null
  try {
    await run(action)
    await settle()
  } catch (error) {
    failure = String(error.message || error)
  }
  // Errors raised as the page settles are this action's.
  await sleep(50)
  const page = await evaluate(`({ url: location.href, title: document.title, html: document.documentElement.outerHTML })`).catch(() => ({ url: "", title: "", html: "" }))
  let expected = null
  if (action.expect !== undefined) {
    expected = await evaluate(`Boolean(${action.expect})`).catch((error) => `raised: ${error.message}`)
  }
  const { cookies } = await send("Network.getCookies", { urls: [origin + "/"] })
  const sessionCookie = cookies.find((c) => c.name === "_web_session")
  results.push({ action, failure, expected, ...page, errors, dialogs, session: sessionCookie ? sessionCookie.value : null })
}
// A file, not stdout: a large write to a pipe is cut short by exit.
writeFileSync(outputFile, JSON.stringify(results))
ws.close()
process.exit(0)
