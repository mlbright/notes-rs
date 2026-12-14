// Reads and seals `_web_session` cookie values for the parity harness, with
// Node's own crypto (no Rails, and none of the Port's code). One JSON line in,
// one out:
//   {"value": escaped cookie value} -> {"session": session JSON text} or {"error": why}
//   {"seal": session JSON text}     -> {"value": escaped cookie value}
// Uses the fixture's test-only secret, so it can only make fixture sessions.
import { createCipheriv, createDecipheriv, pbkdf2Sync, randomBytes } from "node:crypto"
import { readFileSync } from "node:fs"
import { createInterface } from "node:readline"

const secret = readFileSync(new URL("../reference-tools/test-secret-key-base", import.meta.url), "utf8").trim()
const key = pbkdf2Sync(secret, "authenticated encrypted cookie", 1000, 32, "sha256")
const purpose = "cookie._web_session"

function seal(session) {
  const iv = randomBytes(12)
  const cipher = createCipheriv("aes-256-gcm", key, iv)
  const message = JSON.stringify({ _rails: { message: Buffer.from(session).toString("base64"), exp: null, pur: purpose } })
  const text = Buffer.concat([cipher.update(message, "utf8"), cipher.final()])
  return encodeURIComponent([text, iv, cipher.getAuthTag()].map((part) => part.toString("base64")).join("--"))
}

function open(value) {
  const parts = decodeURIComponent(value).split("--")
  if (parts.length !== 3) throw new Error(`${parts.length} parts`)
  const [text, iv, tag] = parts.map((part) => Buffer.from(part, "base64"))
  if (tag.length !== 16) throw new Error("short tag")
  const decipher = createDecipheriv("aes-256-gcm", key, iv)
  decipher.setAuthTag(tag)
  const envelope = JSON.parse(Buffer.concat([decipher.update(text), decipher.final()]).toString("utf8"))
  if (envelope._rails?.pur !== purpose) throw new Error(`purpose ${envelope._rails?.pur}`)
  return Buffer.from(envelope._rails.message, "base64").toString("utf8")
}

for await (const line of createInterface({ input: process.stdin })) {
  const input = JSON.parse(line)
  let answer
  try {
    answer = "seal" in input ? { value: seal(input.seal) } : { session: open(input.value) }
  } catch (error) {
    answer = { error: `${error.name}: ${error.message}` }
  }
  process.stdout.write(`${JSON.stringify(answer)}\n`)
}
