// Своя модель в офисе: просьбы людей через тот же код, что в программе (agos-own.ts).
// node tests/office_ai.mjs           только разбор, без модели
// node tests/office_ai.mjs <адрес>   ещё и ответы настоящей модели
import assert from 'node:assert/strict'
import { registerHooks } from 'node:module'

// В программе эти файлы собирает vite, поэтому пути в них без окончания.
registerHooks({ resolve: (path, context, next) => next(path.startsWith('./agos-') ? `${path}.ts` : path, context) })
const src = '../apps/genoffice/add/packages/agent-core/src'
const { intentOf, language, named, ownStep, spoiled, toHtml } = await import(`${src}/agos-own.ts`)
const { formula } = await import(`${src}/agos-sheet.ts`)

const tools = (...names) => names.map((name) => ({ name, description: '', inputSchema: {} }))
const DOCS = tools('read_blocks', 'insert_content', 'replace_blocks', 'replace_selection', 'apply_ops')
const SHEETS = tools('read_range', 'aggregate_range', 'propose_operations')
const SLIDES = tools('read_slide', 'execute_slide_script', 'apply_ops')
const NOTES = tools('read_blocks', 'apply_ops', 'read_frontmatter')
const PDF = tools('read_pages', 'search_text')

// Подсказки и ответы функций взяты из самой программы.
const paper = [
  ['h1', 'Отчёт о работе склада'],
  ['p', 'В этом месяце склад принял 120 поставок, что на 15 процентов больше чем в прошлом месяце. Сотрудники работали без выходных и успели разобрать все товары до конца недели.'],
  ['p', 'Проблемы были с доставкой из Алматы, машины опаздывали на два дня.'],
  ['p', 'Предлагаем нанять ещё одного водителя.'],
]
const chars = paper.reduce((n, [, t]) => n + t.length, 0)
let now = paper
const docs = (list = paper, tail = 'No selection; cursor is in block 0') =>
  `Document block list:\nThe document has ${list.length} blocks, listed below (index|type|content preview):\n${list.map(([k, t], i) => `${i}|${k}|${t.slice(0, 60)}…`).join('\n')}\nFull-text stats: words 48, characters (no spaces) 250, characters (with spaces) ${list.reduce((n, [, t]) => n + t.length, 0)}\n${tail}`
const html = (list) => list.map(([k, t]) => `<${k}>${t}</${k}>`).join('\n')
const picked = `${docs(paper, 'Current selection: block 2 (part of the text only — see the <sel> markers in the selected content)')}\n\nContent selected by the user (blocks 2-2; ONLY the span inside <sel>…</sel> is selected, the rest of these blocks is shown for context):\n<p>Проблемы были с доставкой из Алматы, <sel>машины опаздывали на два дня</sel>.</p>\nSelected text (29 characters): "машины опаздывали на два дня"`

const rows = [['Статья', 'Январь', 'Февраль'], ['Аренда', 120000, 120000], ['Зарплата', 450000, 470000], ['Реклама', 30000, 55000]]
const sheet = `Active sheet: Расходы (id=sheet-1, data extent about 4 rows × 3 columns)\nMode: imported real xlsx file\nActive sheet data area: A1:C4 (answer data-size questions directly from this — do not tally block by block with read_range)`
const stats = (c) => {
  const v = rows.slice(1).map((r) => r['ABC'.indexOf(c)]).filter((x) => typeof x === 'number')
  const f = (x) => x.toLocaleString('en-US', { maximumFractionDigits: 2 })
  const sum = v.reduce((a, b) => a + b, 0)
  return `Statistics for ${c}1:${c}4:\n- cells: 4, non-empty: 4\n- numeric cells: ${v.length}${v.length ? `, sum: ${f(sum)}, average: ${f(sum / v.length)}, min: ${f(Math.min(...v))}, max: ${f(Math.max(...v))}` : ''}`
}
const deck = `<deck outline>\nThe presentation has 2 pages; page 1 is currently shown. Canvas 1280×960px.\nPage 1 (slideIndex=0):\n  - e_2 | text | "План развития нашей компании на следующий год"\n  - e_3 | text | "Коротко о главном"\nPage 2 (slideIndex=1):\n  - e_2 | text | "Открыть магазин в Астане"\n(Use read_slide to see element positions/sizes/colors)\n</deck outline>`
const notes = `## Document state\n3 top-level blocks:\n\n0 | h1 | Заметки\n1 | paragraph | Купить молоко и хлеб.\n2 | paragraph | Позвонить Асель в пятницу.`
const letter = 'Договор аренды. Арендатор платит 200000 тенге в месяц до 5 числа. Договор действует до 31 декабря 2027 года. За просрочку пеня 0,5 процента в день.'

function run(name, input) {
  if (name === 'read_blocks') return 'startIndex' in input ? '# Заметки\n\nКупить молоко и хлеб.\n\nПозвонить Асель в пятницу.' : html(now.slice(input.startBlockIndex, input.endBlockIndex + 1))
  if (name === 'read_range') return `Read metadata: requested range ${input.range}.\n\tA\tB\tC\n${rows.map((r, i) => `${i + 1}\t${r.join('\t')}`).join('\n')}`
  if (name === 'aggregate_range') return stats(input.range[0])
  if (name === 'read_pages') return `[Page 1]\n${letter}`
}

/** Доводит просьбу до вопроса модели или до готового шага. */
function open(kit, ask, context) {
  now = context.includes('Мы палучили') ? [['p', 'Мы палучили ваше писмо и ответем завтра.']] : paper
  const messages = [{ role: 'user', text: `${ask}\n\n${context}` }]
  for (;;) {
    const step = ownStep('', messages, kit)
    if (step.kind !== 'call' || step.calls.some((c) => !/^(read|aggregate)_/.test(c.name))) return step
    const results = step.calls.map((c, i) => ({ id: `${i}`, name: c.name, output: run(c.name, c.input) }))
    messages.push({ role: 'assistant', text: '', toolCalls: [] }, { role: 'tool', results })
  }
}

// ---- разбор ----

for (const [ask, want] of [
  ['Сделай второй абзац короче', 'replace'], ['Исправь ошибки', 'replace'], ['Переведи на английский', 'replace'], ['Убери последний абзац', 'delete'],
  ['Добавь пункт про аптеку', 'insert'], ['Напиши письмо клиенту', 'insert'], ['Продолжи текст с конца', 'insert'], ['О чём этот документ?', 'talk'],
  ['Изложи ключевые пункты', 'talk'], ['Какой абзац добавить?', 'talk'], ['Сделай выводы', 'talk'], ['Посчитай итог по январю', 'replace'], ['Привет', 'talk'], ['Make it shorter', 'replace'],
]) assert.equal(intentOf(ask), want, ask)
assert.equal(formula('=СУММ(B2:B4;C2)'), '=SUM(B2:B4,C2)')
assert.equal(toHtml('# А\n- б\n- <в>\nг'), '<h1>А</h1><ul><li>б</li><li>&lt;в&gt;</li></ul><p>г</p>')

const kinds = ['заголовок', 'абзац', 'абзац', 'заголовок', 'абзац']
for (const [ask, want] of [
  ['Сделай второй абзац короче', [2]], ['Удали последний абзац', [4]], ['Сократи 3-й абзац', [4]], ['Перепиши абзац 1', [1]], ['Убери предпоследний абзац', [2]],
  ['Переведи заголовок', [0]], ['Переведи все заголовки', [0, 3]], ['Удали десятый абзац', []], ['Сделай этот абзац короче', undefined], ['Исправь ошибки', undefined],
]) assert.deepEqual(named(ask, kinds), want, ask)

let step = open(DOCS, 'Сделай второй абзац короче', docs())
assert(step.messages.at(-1).text.startsWith('Текст (абзац):\nПроблемы'))
assert.deepEqual(step.read('{"text":"Раз"}').calls, [{ name: 'replace_blocks', input: { startBlockIndex: 2, endBlockIndex: 2, html: '<p>Раз</p>' } }])
assert(step.read('{"text":"Ра').text.startsWith('Не получилось'))
assert.deepEqual(open(DOCS, 'Удали последний абзац', docs()).calls, [{ name: 'apply_ops', input: { ops: [{ op: 'deleteBlocks', target: { blockIndexes: [3] } }] } }])
step = open(DOCS, 'Сделай тон мягче', docs())
assert.deepEqual(step.read('{"changes":[{"n":1,"text":"Раз"},{"n":2,"text":"Два"}]}').calls.map((c) => [c.input.startBlockIndex, c.input.html]), [[2, '<p>Два</p>'], [1, '<p>Раз</p>']])
for (const [was, now, want] of [['120 поставок', '125 deliveries', true], ['200 000 тенге', '200,000 tenge', false], ['два дня', '2 days', false], ['5 дней', 'five days', false], ['0,5 %', '0.5%', false]])
  assert.equal(spoiled(was, now), want, was)
// Модель вернула текст как был: спрашиваем иначе и только о том, что осталось, а потом говорим прямо.
for (const [ask, want] of [['Переведи на английский', 'English'], ['Переведи с английского на казахский', 'Kazakh'], ['Translate to German', 'German'], ['Переведи', undefined]])
  assert.equal(language(ask)?.name, want, ask)
step = open(DOCS, 'Переведи заголовок на английский', docs()).read('{"text":"Отчёт о работе склада"}')
assert(step.kind === 'ask' && step.system.includes('English') && step.messages.at(-1).text.includes(paper[0][1]))
assert.equal(step.read('{"English":"Warehouse report"}').calls[0].input.html, '<h1>Warehouse report</h1>')
assert(step.read('{"English":"Отчёт о складе"}').text.startsWith('Не получилось'))
step = open(DOCS, 'Переведи на английский', docs()).read('{"changes":[{"n":1,"text":"Report"},{"n":3,"text":"Two days late"}]}')
assert(step.messages[0].text.startsWith('Text:\n[2] В этом') && step.messages[0].text.includes('[4] Предлагаем') && !step.messages[0].text.includes('[3]'))
assert.deepEqual(step.read('{"changes":[{"n":2,"text":"a"},{"n":4,"text":"b"}]}').calls.map((c) => c.input.startBlockIndex), [3, 2, 1, 0])
assert(step.read('{"changes":[{"n":2,"text":"a"}]}').note)
// Остался один кусок: о нём спрашиваем отдельно, соседние не трогаем.
step = open(DOCS, 'Переведи на английский', docs()).read('{"changes":[{"n":1,"text":"Report"},{"n":2,"text":"125"},{"n":3,"text":"Late"},{"n":4,"text":"Driver"}]}')
assert.deepEqual(step.read('{"English":"120, 15"}').calls.map((c) => c.input.html), ['<p>Driver</p>', '<p>Late</p>', '<p>120, 15</p>', '<h1>Report</h1>'])
assert.equal(open(DOCS, 'Исправь ошибки', docs()).read('{"changes":[{"n":4,"text":"Предлагаем нанять ещё одного водителя."}]}').text, 'Менять здесь нечего.')
step = open(DOCS, 'Сделай официальнее', picked)
assert.deepEqual(step.read('{"text":"задержка <2 дня"}').calls, [{ name: 'replace_selection', input: { html: 'задержка &lt;2 дня' } }])
step = open(DOCS, 'Напиши объявление', 'The document is currently blank.')
assert.deepEqual(step.read('{"text":"Ура"}').calls, [{ name: 'insert_content', input: { html: '<p>Ура</p>', afterBlockIndex: -1 } }])
assert.equal(open(DOCS, 'Сделай заголовок красным', docs()).kind, 'say')
// Длинный документ читается вокруг курсора.
const long = Array.from({ length: 200 }, (_, i) => ['p', `Абзац ${i}. ${'слово '.repeat(30)}`])
const first = ownStep('', [{ role: 'user', text: `О чём текст?\n\n${docs(long, 'No selection; cursor is in block 100')}` }], DOCS).calls[0].input
assert(first.startBlockIndex > 80 && first.startBlockIndex <= 100 && first.endBlockIndex < 130, JSON.stringify(first))
const ops = (s) => s.calls.flatMap((c) => c.input.operations).map((o) => (o.address ? `${o.address}=${o.formula ?? o.value}` : `${o.op} ${o.row ?? o.column ?? `${o.range} ${o.byColumn} ${o.order}`}`)).join(' ')
assert(open(SHEETS, 'Сколько потратили в феврале?', sheet).messages.at(-1).text.includes('Февраль: сумма 645000, среднее 215000, меньше всего 55000 (Реклама), больше всего 470000 (Зарплата)'))
for (const [ask, want] of [
  ['Посчитай итог по январю', 'A5=Итого B5==SUM(B2:B4)'],
  ['Посчитай среднее', 'A5=Среднее B5==AVERAGE(B2:B4) C5==AVERAGE(C2:C4)'],
  ['Добавь столбец с разницей между февралём и январём', 'D1=Разница D2==C2-B2 D3==C3-B3 D4==C4-B4'],
  ['Отсортируй по январю по убыванию', 'sort_range A2:C4 B desc'],
  ['Удали строку с рекламой', 'delete_rows 4'],
  ['Удали столбец Февраль', 'delete_cols C'],
]) assert.equal(ops(open(SHEETS, ask, sheet)), want, ask)
step = open(SHEETS, 'Добавь столбец с налогом 12 процентов от января', sheet)
assert.equal(ops(step.read('{"title":"Налог","formula":"=B2*0.12"}')), 'D1=Налог D2==B2*0.12 D3==B3*0.12 D4==B4*0.12')
assert.equal(step.read('{"title":"Налог","formula":"=1"}').kind, 'say')
step = open(SHEETS, 'Добавь интернет, 15000 в январе', sheet)
assert.equal(ops(step.read('{"Статья":"Интернет","Январь":15000,"Февраль":null}')), 'A5=Интернет B5=15000')
step = open(SHEETS, 'Поменяй аренду в январе на 130 000', sheet)
assert.equal(ops(step.read('{"changes":[{"row":"2. Аренда","column":"B. Январь","value":"130 000"},{"row":"2. Аренда","column":"C. Февраль","value":"120000"}]}')), 'B2=130000')
step = open(SLIDES, 'Сократи заголовок', deck)
assert.deepEqual(step.read('{"changes":[{"n":1,"text":"План \\"27\\""}]}').calls[0].input, { slideIndex: 0, code: 'setText("e_2", "План \\"27\\"");' })
step = open(NOTES, 'Добавь пункт', notes)
assert.deepEqual(step.read('{"text":"Аптека"}').calls[0].input.ops, [{ op: 'insertContent', after: 2, markdown: 'Аптека' }])
assert(open(PDF, 'Сколько платить?', 'Current document: "a.pdf", 1 pages; the user is viewing page 1.').messages.at(-1).text.includes('200000'))
// После правки модель не спрашивают.
assert.equal(ownStep('', [{ role: 'user', text: 'Сократи' }, { role: 'assistant', text: '', toolCalls: [] }, { role: 'tool', results: [{ id: '1', name: 'replace_blocks', output: 'ok' }] }], DOCS).kind, 'say')
console.log(`разбор: верно (${chars} букв в образце)`)

// ---- модель ----

const url = process.argv[2]
if (!url) process.exit()
const say = (re) => (s) => assert.match(s, re)
const only = (...where) => (_, calls) => assert.deepEqual(calls.map((c) => c.input.startBlockIndex ?? c.input.afterBlockIndex ?? c.input.ops?.[0].target?.blockIndexes?.[0] ?? c.input.ops?.[0].after), where)
const cells = (re) => (_, calls) => assert.match(calls[0].input.operations.map((o) => `${o.address}=${o.formula ?? o.value}`).join(' '), re)
const cases = [
  [DOCS, 'О чём этот документ?', docs(), say(/склад/i)],
  [DOCS, 'Изложи ключевые пункты', docs(), say(/120/)],
  [DOCS, 'Сделай первый абзац короче', docs(), (s, c) => { only(1)(s, c); assert(c[0].input.html.length < paper[1][1].length + 7) }],
  [DOCS, 'Сделай тон профессиональнее', docs(), (_, c) => assert(c.length >= 1)],
  [DOCS, 'Переведи заголовок на английский', docs(), (s, c) => { only(0)(s, c); say(/warehouse/i)(s) }],
  [DOCS, 'Переведи последний абзац на английский', docs(), (s, c) => { only(3)(s, c); say(/driver/i)(s) }],
  [DOCS, 'Переведи последний абзац на английский', docs(), (s, c) => { only(3)(s, c); say(/driver/i)(s) }, '{"text":"Предлагаем нанять ещё одного водителя."}'],
  [DOCS, 'Переведи на английский', docs(), (_, c) => { assert.equal(c.length, 4); for (const x of c) assert.doesNotMatch(x.input.html, /[а-яё]/i); assert.match(c[2].input.html, /120/) }, '{"changes":[{"n":2,"text":"This month the warehouse took in 120 deliveries."}]}'],
  [DOCS, 'Переведи заголовок на английский', docs(), (s, c) => { only(0)(s, c); say(/warehouse/i)(s) }, '{"text":"Отчёт о работе склада"}'],
  [DOCS, 'Переведи на английский', docs(), (_, c) => { assert.equal(c.length, 4); for (const x of c) assert.doesNotMatch(x.input.html, /[а-яё]/i); assert.match(c[2].input.html, /120/) }],
  [DOCS, 'Допиши в конец абзац с благодарностью сотрудникам', docs(), (s, c) => { only(3)(s, c); say(/благодар|спасибо/i)(c[0].input.html); assert(!c[0].input.html.includes('120 поставок')) }],
  [DOCS, 'Удали абзац про Алматы', docs(), only(2)],
  [DOCS, 'Исправь ошибки', docs([['p', 'Мы палучили ваше писмо и ответем завтра.']]), say(/получили ваше письмо и ответим завтра/i)],
  [DOCS, 'Перепиши официально', picked, (s, c) => { assert.equal(c[0].name, 'replace_selection'); assert.match(c[0].input.html, /^[^:«]*два дня[^:»]*$/) }],
  [DOCS, 'Напиши короткое письмо клиенту: доставка задержится на два дня, извинись', 'The document is currently blank.', say(/два дня|2 дня/i)],
  [NOTES, 'Добавь пункт: зайти в аптеку', notes, say(/аптек/i)],
  [NOTES, 'Что мне нужно сделать в пятницу?', notes, say(/асель/i)],
  [SHEETS, 'Добавь столбец с налогом 12 процентов от января', sheet, cells(/D2==B2\*(0\.12|12\/100)/)],
  [SHEETS, 'Поменяй аренду в январе на 130000', sheet, cells(/^B2=130000$/)],
  [SHEETS, 'Составь таблицу: молоко 500 тенге, хлеб 200 тенге', 'Active sheet: Лист1 (id=sheet-1)\nThe active sheet is empty.', cells(/A2=молоко B2=500.* A3=хлеб B3=200/i)],
  [SHEETS, 'На что ушло больше всего денег в январе?', sheet, say(/зарплат/i)],
  [SHEETS, 'Сколько всего потратили в феврале?', sheet, say(/645[\s.,  ]?000/)],
  [SHEETS, 'Запиши в новой строке расходы на интернет: 15000 в январе и 16000 в феврале', sheet, cells(/A5=.*интернет B5=15000 C5=16000/i)],
  [SLIDES, 'Сделай заголовок короче', deck, (_, c) => assert.match(c[0].input.code, /^setText\("e_2", ".{3,44}"\);$/)],
  [SLIDES, 'О чём эта презентация?', deck, say(/план|развити/i)],
  [PDF, 'Сколько платить за аренду и до какого числа?', 'Current document: "Договор.pdf", 1 pages; the user is viewing page 1.', say(/200[\s.,  ]?000[\s\S]*5/)],
]
const [part, parts] = (process.argv[3] ?? '0/1').split('/').map(Number)
let bad = 0
for (const [i, [kit, ask, context, check, echo]] of cases.entries()) {
  if (i % parts !== part) continue
  let s = open(kit, ask, context)
  assert.equal(s.kind, 'ask', ask)
  // Как если бы модель вернула текст без изменений: проверяется второй вопрос.
  if (echo) s = s.read(echo)
  const began = Date.now()
  let r, text, end, asked = 0
  // Как agos-stream.ts: разбор ответа может спросить ещё раз.
  for (;;) {
    const body = {
      messages: [{ role: 'system', content: s.system }, ...s.messages.map((m) => ({ role: m.role, content: m.text }))],
      max_tokens: 2048, temperature: 0, chat_template_kwargs: { enable_thinking: false },
      ...(s.schema ? { response_format: { type: 'json_schema', json_schema: { name: 'reply', schema: s.schema } } } : {}),
    }
    r = await (await fetch(`${url}/v1/chat/completions`, { method: 'POST', body: JSON.stringify(body) })).json()
    text = r.choices?.[0].message.content ?? JSON.stringify(r)
    asked += 1
    end = s.read?.(text)
    if (end?.kind !== 'ask') break
    console.log(`(спрошена ещё раз: ${text.replace(/\s+/g, ' ')})`)
    s = end
  }
  const calls = end?.calls ?? []
  let verdict = 'верно'
  try {
    assert(!s.read || calls.length, 'правки нет')
    check(text, calls)
  } catch (e) {
    verdict = `НЕТ: ${e.message.split('\n')[0]}`
    bad += 1
  }
  console.log(`--- ${ask}\n${text}\n${s.read ? `${JSON.stringify(calls)}\n` : ''}[${verdict}] вопросов ${asked}, ${((Date.now() - began) / 1000).toFixed(1)} с, на входе ${r.usage?.prompt_tokens}, ответ ${r.usage?.completion_tokens}`)
}
console.log(`не справилась: ${bad}`)
process.exit(bad ? 1 : 0)
