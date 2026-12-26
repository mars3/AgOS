// Помощник в открытом офисе: просьба, правка, выбор другого ИИ, сохранение. Запускает tests/office_inside.sh
import assert from 'node:assert/strict'

const sleep = (ms) => new Promise((done) => setTimeout(done, ms))
const until = async (what, probe, seconds = 30) => {
  for (let i = 0; i < seconds * 4; i++) {
    const got = await probe()
    if (got) return got
    await sleep(250)
  }
  assert.fail(`не дождались: ${what}`)
}

const targets = async () => (await fetch('http://127.0.0.1:9333/json')).json()

async function open(part) {
  const target = await until(`страница ${part}`, async () => (await targets()).find((t) => t.url.includes(part)))
  const ws = new WebSocket(target.webSocketDebuggerUrl)
  await new Promise((done, fail) => ((ws.onopen = done), (ws.onerror = fail)))
  const waiting = new Map()
  let id = 0
  ws.onmessage = ({ data }) => {
    const m = JSON.parse(data)
    waiting.get(m.id)?.(m)
  }
  const send = (method, params = {}) =>
    new Promise((done) => {
      waiting.set(++id, done)
      ws.send(JSON.stringify({ id, method, params }))
    })
  const js = async (expression) => {
    const { result } = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true })
    assert(!result.exceptionDetails, JSON.stringify(result.exceptionDetails))
    return result.result.value
  }
  const key = async (key, code, vk, modifiers = 0, text) => {
    await send('Input.dispatchKeyEvent', { type: 'keyDown', key, code, windowsVirtualKeyCode: vk, modifiers, text })
    await send('Input.dispatchKeyEvent', { type: 'keyUp', key, code, windowsVirtualKeyCode: vk, modifiers })
  }
  const click = (selector, text = '') =>
    until(`${selector} ${text}`, () =>
      js(`(() => { const e = [...document.querySelectorAll(${JSON.stringify(selector)})].find((e) => e.textContent.includes(${JSON.stringify(text)}));
        if (e) e.click(); return !!e })()`),
    )
  const has = (text) =>
    until(text, () => js(`document.body.textContent.includes(${JSON.stringify(text)})`)).catch(async (e) => {
      console.log('на экране:', (await js('document.body.innerText')).slice(-1500))
      throw e
    })
  const ask = async (text) => {
    await until('поле просьбы', () => js(`(() => { const e = [...document.querySelectorAll('textarea')].find((e) => /ИИ|правк/.test(e.placeholder)); e?.focus(); return !!e })()`))
    await send('Input.insertText', { text })
    // Пока помощник дописывает прошлый ответ, Enter он пропускает и слова остаются в поле.
    await until('просьба ушла', async () => {
      await key('Enter', 'Enter', 13, 0, '\r')
      await sleep(250)
      return js(`![...document.querySelectorAll('textarea')].some((e) => e.value.includes(${JSON.stringify(text)}))`)
    })
  }
  return { js, key, click, has, ask, close: () => ws.close() }
}

const home = await open('app/out/renderer/index.html')
const strange = await home.js(`document.body.innerText.match(/GenOffice|Genspark/g)`)
assert.equal(strange, null, 'на главном экране чужое название')
home.close()

const docs = await open('//docs/')
await docs.has('Своя модель, без интернета').catch(() => {})
await docs.ask('Сделай третий абзац короче')
await docs.has('Продажи выросли на 12%.')
await docs.has('Вернуть как было')
console.log('офис: своя модель поправила абзац')
assert.equal(await docs.js(`document.body.innerText.match(/GenOffice|Genspark/g)`), null, 'в документе чужое название')

await docs.click('.ai-model-chip')
await docs.click('.ai-model-item', 'Чужой ИИ')
await docs.ask('Какой сегодня день?')
await docs.has('Ответ от test/cloud.')
console.log('офис: отвечает подключённый ИИ')

await docs.click('.ai-model-chip')
await docs.click('.ai-model-manage')
await docs.js(`document.querySelector('.ProseMirror, [contenteditable=true]')?.focus()`)
await docs.key('s', 'KeyS', 83, 2)
await sleep(4000)
docs.close()
