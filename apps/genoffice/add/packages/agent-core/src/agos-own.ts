/**
 * AgOS: работа со своей моделью (Qwen 2B, окно 4096 токенов).
 *
 * Просьбы офиса рассчитаны на большие модели: одни правила и функции не помещаются в её окно.
 * Поэтому для неё офис сам читает документ, сам решает по словам просьбы, вопрос это или правка,
 * и просит модель только о тексте. Правки она отдаёт в строгом виде (JSON по схеме), а в вызовы
 * функций офиса их превращает этот файл. Подключённые ИИ работают как в исходной программе.
 */
import type { AgentMessage, AgentToolCall, AgentToolDef } from './types'

export const OWN_MODEL = 'own'

type Json = Record<string, unknown>
type Call = { name: string; input: Json }

export type OwnStep =
  /** офис сам вызывает свои функции, модель не спрашивает */
  | { kind: 'call'; calls: Call[] }
  | { kind: 'say'; text: string }
  /** вопрос модели; со схемой ответ целиком разбирает `read` */
  | { kind: 'ask'; system: string; messages: AgentMessage[]; schema?: Json; read?: (text: string) => OwnStep }

/** Столько букв документа помещается вместе с ответом. */
const ROOM = 4000
const MAX_ROWS = 40

const cut = (s: string, n = ROOM) => (s.length > n ? `${s.slice(0, n)}…` : s)

// Слова просьбы. Начала слов, как в службе ИИ (agent/src/skills.rs).
const has = (s: string, stems: string) =>
  new RegExp(`(^|[^а-яёa-z])(${stems})`, 'i').test(s.replace(/ё/g, 'е'))
const INSERT =
  'добав|допиш|допол|продолж|встав|впиш|напиш|напеч|состав|придум|сочин|созда|add |append|write|continue|insert|create|draft'
const DELETE = 'удал|убер|убра|сотр|вычеркн|delete|remove'
const REPLACE =
  'сократ|сокращ|короч|укорот|перепиш|переписа|переформул|перефраз|исправ|поправ|замен|измен|поменя|перевед|перевест|улучш|сдела|упрост|расшир|разверн|офици|вежлив|заполн|отредакт|оформ|посчита|подсчита|вычисл|рассчита|сложи|просумм|запиш|постав|shorten|rewrite|rephrase|fix|correct|replace|change|translate|improve|make |simplify|expand|polish|fill|edit|calculate|compute|sum '
/** «Сделай выводы», «какой пункт добавить?»: человек ждёт ответа, а не правки. */
const TALK = 'сделай вывод|сделай выжим|сделай обзор|какие|какой|какая|какое|как |что |почему|зачем|сколько|кто |где |когда|есть ли|объясн|расскаж|излож|перечисл|назов|найди|проанализ|what|why|how|who|when|where|which|is |are |does |explain|summar|list '

/** Оформление и картинки: слова модель правит, а это нет. Честнее сказать сразу. */
const LOOKS =
  'жирн|курсив|подчеркн|шрифт|цвет|красн|синим|зелен|выровн|по центру|отступ|интервал|размер|диаграмм|график|картинк|изображен|рисун|bold|italic|font|colou?r|align|chart|picture|image'
const CANNOT: OwnStep = {
  kind: 'say',
  text: 'Своя модель правит только текст и числа. Оформление, картинки и диаграммы меняются кнопками сверху, или выберите подключённый ИИ.',
}

type Intent = 'talk' | 'insert' | 'delete' | 'replace'
export function intentOf(ask: string): Intent {
  const s = ask.trim().toLowerCase()
  if (new RegExp(`^(${TALK})`, 'i').test(s) || s.endsWith('?')) return 'talk'
  if (has(s, DELETE)) return 'delete'
  if (has(s, INSERT)) return 'insert'
  if (has(s, REPLACE)) return 'replace'
  return 'talk'
}

const BASE =
  'Ты помощник в офисной программе AgOS. Отвечай на языке просьбы, коротко и простыми словами. Опирайся только на данный текст, ничего не выдумывай.'

/** Просьба и то, что офис добавил к ней сам. */
const CONTEXT =
  /\n\n(?=\[Current state\.|Document block list:|The document is currently blank|Selection-only request|Active sheet:|<deck outline>|## Document state|Current document:|\[Content omitted)/
function split(text: string): { ask: string; context: string } {
  const at = text.search(CONTEXT)
  return at < 0 ? { ask: text.trim(), context: '' } : { ask: text.slice(0, at).trim(), context: text.slice(at).trim() }
}

const line = (properties: Json): Json => ({
  type: 'object',
  properties,
  required: Object.keys(properties),
  additionalProperties: false,
})
const list = (items: Json, maxItems: number): Json => ({ type: 'array', items, minItems: 1, maxItems })
const TEXT: Json = { type: 'string', minLength: 1 }

const LONG: OwnStep = {
  kind: 'say',
  text: 'Не получилось: для своей модели это слишком большой кусок. Выделите часть текста и попросите ещё раз или выберите подключённый ИИ.',
}
/** Ответ по схеме. Оборванный (не хватило места) разобрать нельзя, и правок по нему нет. */
function parsed<T>(use: (v: T) => Call[]): (text: string) => OwnStep {
  return (text) => {
    let v: T
    try {
      v = JSON.parse(text) as T
    } catch {
      return LONG
    }
    const calls = use(v)
    return calls.length ? { kind: 'call', calls } : { kind: 'say', text: 'Менять здесь нечего.' }
  }
}

// ---- документ и заметки: пронумерованные куски текста ----

interface Block {
  /** номера в документе, обычно одинаковые */
  from: number
  to: number
  kind: string
  text: string
}

const unhtml = (s: string) =>
  s
    .replace(/<br\s*\/?>/g, '\n')
    .replace(/<\/(td|th)>/g, ' | ')
    .replace(/<\/tr>/g, '\n')
    .replace(/<[^>]*>/g, '')
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&nbsp;/g, ' ')
    .replace(/&amp;/g, '&')
    .trim()
const html = (s: string) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')

const KIND: Record<string, string> = { li: 'пункт', table: 'таблица', pre: 'код', blockquote: 'цитата' }
const kindOf = (tag: string) => (/^h[1-6]$/.test(tag) ? 'заголовок' : (KIND[tag] ?? 'абзац'))

function htmlBlocks(source: string, first: number, count: number): Block[] {
  const out: Block[] = []
  for (const m of source.matchAll(/<(h[1-6]|p|li|pre|blockquote|table)\b[^>]*>([\s\S]*?)<\/\1>/g)) {
    out.push({ from: first + out.length, to: first + out.length, kind: kindOf(m[1]!), text: unhtml(m[2]!) })
  }
  // Число кусков не сошлось: номерам верить нельзя, работаем со всем сразу.
  return out.length === count ? out : [{ from: first, to: first + count - 1, kind: 'текст', text: unhtml(source) }]
}

function markdownBlocks(source: string, first: number, count: number): Block[] {
  const parts = source.split(/\n{2,}/).filter((p) => p.trim())
  if (parts.length !== count || source.includes('```'))
    return [{ from: first, to: first + count - 1, kind: 'текст', text: source.trim() }]
  return parts.map((p, i) => ({
    from: first + i,
    to: first + i,
    kind: p.startsWith('#') ? 'заголовок' : /^([-*+]|\d+\.) /.test(p) ? 'список' : 'абзац',
    text: p.trim(),
  }))
}

/** Человек считает абзацы без заголовков, поэтому у абзаца два номера: свой и общий. */
function shown(blocks: Block[]): string {
  let p = 0
  return blocks
    .map((b, i) => `[${i + 1}] ${b.kind}${b.kind === 'абзац' ? ` ${++p}` : ''}: ${b.text || '(пусто)'}`)
    .join('\n')
}

/** Разметка, которую модель пишет сама: заголовки, пункты, абзацы. */
export function toHtml(text: string, kind = 'абзац'): string {
  const out: string[] = []
  let items: string[] = []
  const flush = () => {
    if (items.length) out.push(`<ul>${items.join('')}</ul>`)
    items = []
  }
  for (const raw of text.split('\n')) {
    const s = raw.trim().replace(/\*\*(.+?)\*\*/g, '$1')
    if (!s) continue
    const h = /^(#{1,6})\s+(.*)/.exec(s)
    const li = /^[-*•]\s+(.*)/.exec(s)
    if (li) {
      items.push(`<li>${html(li[1]!)}</li>`)
      continue
    }
    flush()
    if (h) out.push(`<h${h[1]!.length}>${html(h[2]!)}</h${h[1]!.length}>`)
    else if (kind === 'заголовок') out.push(`<h1>${html(s)}</h1>`)
    else if (kind === 'пункт') items.push(`<li>${html(s)}</li>`)
    else out.push(`<p>${html(s)}</p>`)
  }
  flush()
  return out.join('')
}

interface Paper {
  replace(b: Block, text: string): Call
  remove(b: Block): Call
  insert(after: number, text: string): Call
}

const DOCS: Paper = {
  replace: (b, text) => ({
    name: 'replace_blocks',
    input: { startBlockIndex: b.from, endBlockIndex: b.to, html: toHtml(text, b.kind) },
  }),
  remove: (b) => ({
    name: 'apply_ops',
    input: { ops: [{ op: 'deleteBlocks', target: { blockIndexes: Array.from({ length: b.to - b.from + 1 }, (_, i) => b.from + i) } }] },
  }),
  insert: (after, text) => ({ name: 'insert_content', input: { html: toHtml(text), afterBlockIndex: after } }),
}
const MARKDOWN: Paper = {
  replace: (b, text) => ({
    name: 'apply_ops',
    input: { ops: [{ op: 'replaceBlocks', target: { start: b.from, end: b.to }, markdown: text }] },
  }),
  remove: (b) => ({
    name: 'apply_ops',
    input: { ops: [{ op: 'deleteBlocks', target: { start: b.from, end: b.to } }] },
  }),
  insert: (after, text) => ({
    name: 'apply_ops',
    input: { ops: [{ op: 'insertContent', after, markdown: text }] },
  }),
}

function askPaper(paper: Paper, ask: string, before: AgentMessage[], blocks: Block[], part: boolean): OwnStep {
  const intent = intentOf(ask)
  const text = shown(blocks)
  const about = part ? 'Часть документа' : 'Документ'
  const user = (body: string): AgentMessage[] => [...before, { role: 'user', text: body }]
  if (intent === 'talk') {
    const note = part ? ' Ты видишь только часть документа, скажи об этом.' : ''
    return { kind: 'ask', system: BASE + note, messages: user(`${about}:\n${text || '(пусто)'}\n\n${ask}`) }
  }
  if (intent === 'insert' || !blocks.length) {
    const last = blocks.length
    return {
      kind: 'ask',
      system: `${BASE} Напиши новый текст для документа по просьбе. text: только новый текст, без пояснений и без того, что в документе уже есть. after: номер куска, после которого его вставить (${last} это конец, 0 это начало).`,
      messages: user(`${about}:\n${text || '(пусто)'}\n\nПросьба: ${ask}`),
      schema: line({ after: { type: 'integer', minimum: 0, maximum: last }, text: TEXT }),
      read: parsed<{ after: number; text: string }>((v) => [
        paper.insert(v.after > 0 ? (blocks[Math.min(v.after, last) - 1]?.to ?? -1) : -1, v.text),
      ]),
    }
  }
  const n: Json = { type: 'integer', minimum: 1, maximum: blocks.length }
  // С конца: номера ещё не изменённых кусков остаются верными.
  const down = <T extends { n: number }>(v: T[]) =>
    [...new Map(v.map((c) => [c.n, c])).values()].filter((c) => blocks[c.n - 1]).sort((a, b) => b.n - a.n)
  if (intent === 'delete') {
    return {
      kind: 'ask',
      system: `${BASE} Выбери, какие куски документа человек просит удалить. n: номер куска в квадратных скобках.`,
      messages: user(`${about}:\n${text}\n\nПросьба: ${ask}`),
      schema: line({ blocks: list(line({ n }), blocks.length) }),
      read: parsed<{ blocks: { n: number }[] }>((v) => down(v.blocks).map((c) => paper.remove(blocks[c.n - 1]!))),
    }
  }
  return {
    kind: 'ask',
    system: `${BASE} Перепиши по просьбе куски документа. Верни только те куски, которых касается просьба. n: номер куска в квадратных скобках, text: его новый текст целиком, без номера и пояснений.`,
    messages: user(`${about}:\n${text}\n\nПросьба: ${ask}`),
    schema: line({ changes: list(line({ n, text: TEXT }), blocks.length) }),
    read: parsed<{ changes: { n: number; text: string }[] }>((v) =>
      down(v.changes)
        .filter((c) => c.text.trim() !== blocks[c.n - 1]!.text)
        .map((c) => paper.replace(blocks[c.n - 1]!, c.text)),
    ),
  }
}

/** Какие куски прочитать: всё, если помещается, иначе вокруг курсора. */
function range(context: string, count: number): [number, number] {
  const chars = Number(/characters \(with spaces\) (\d+)/.exec(context)?.[1] ?? 0)
  const fit = chars > ROOM ? Math.max(1, Math.floor((count * ROOM) / chars)) : count
  if (fit >= count) return [0, count - 1]
  const cursor = Number(/cursor is in block (\d+)/.exec(context)?.[1] ?? 0)
  const from = Math.max(0, Math.min(cursor - Math.floor(fit / 3), count - fit))
  return [from, from + fit - 1]
}

// ---- таблица ----

const letters = (n: number): string => (n > 26 ? letters(Math.floor((n - 1) / 26)) : '') + String.fromCharCode(65 + ((n - 1) % 26))
const column = (s: string) => [...s].reduce((n, c) => n * 26 + c.charCodeAt(0) - 64, 0)
const RUSSIAN: Record<string, string> = {
  СУММ: 'SUM', СРЗНАЧ: 'AVERAGE', МАКС: 'MAX', МИН: 'MIN', СЧЁТ: 'COUNT', СЧЕТ: 'COUNT', ЕСЛИ: 'IF', ОКРУГЛ: 'ROUND',
}
export const formula = (s: string) =>
  s.replace(/[А-ЯЁ]+(?=\()/g, (w) => RUSSIAN[w] ?? w).replace(/;/g, ',').trim()

function askSheet(ask: string, context: string, before: AgentMessage[], results: { name: string; output: string }[]): OwnStep {
  const sheet = /Active sheet: .*\(id=([^,)]+)/.exec(context)?.[1] ?? ''
  const area = /data area: ([A-Z]+)(\d+)(?::([A-Z]+)(\d+))?/.exec(context)
  const right = column(area?.[3] ?? area?.[1] ?? 'A')
  const bottom = Number(area?.[4] ?? area?.[2] ?? 0)
  if (!results.length && area) {
    const rows = Math.min(bottom, MAX_ROWS)
    const calls: Call[] = [{ name: 'read_range', input: { range: `A1:${letters(Math.min(right, 12))}${rows}` } }]
    // Складывать модель не умеет, итоги по столбцам считает офис.
    for (let c = 1; c <= Math.min(right, 8); c += 1)
      calls.push({ name: 'aggregate_range', input: { range: `${letters(c)}1:${letters(c)}${bottom}`, topValues: 0 } })
    return { kind: 'call', calls }
  }
  const grid = results.find((r) => r.name === 'read_range')?.output.replace(/^Read metadata[^\n]*\n/, '') ?? ''
  const totals = results
    .filter((r) => r.name === 'aggregate_range')
    .flatMap((r) => {
      const m = /Statistics for ([A-Z]+)\d[\s\S]*numeric cells: (\d+), sum: ([^\s]+), average: ([^\s]+), min: ([^\s]+), max: ([^\s]+)/.exec(r.output)
      const plain = (s: string) => s.replace(/,(?=\d{3})/g, '').replace(/,$/, '')
      return m && m[2] !== '0'
        ? [`Столбец ${m[1]}: сумма ${plain(m[3]!)}, среднее ${plain(m[4]!)}, меньше всего ${plain(m[5]!)}, больше всего ${plain(m[6]!)}`]
        : []
    })
  const table = [
    `Таблица (сверху буквы столбцов, слева номера строк)${bottom > MAX_ROWS ? `, показаны первые ${MAX_ROWS} строк из ${bottom}` : ''}:`,
    cut(grid) || '(пусто)',
    ...(totals.length ? ['Посчитано по всей таблице:', ...totals] : []),
  ].join('\n')
  if (intentOf(ask) === 'talk')
    return {
      kind: 'ask',
      system: `${BASE} Сам не складывай и не считай: бери готовые числа из «Посчитано».`,
      messages: [...before, { role: 'user', text: `${table}\n\n${ask}` }],
    }
  const free = `Первая свободная строка: ${bottom + 1}. Первый свободный столбец: ${letters(area ? right + 1 : 1)}.`
  return {
    kind: 'ask',
    system: `${BASE} Ты меняешь таблицу. Верни ячейки, которые нужно записать: address это буква столбца и номер строки, value это текст, число или формула. Всё, что можно посчитать, пиши формулой с английскими именами: =SUM(B2:B4), =AVERAGE(B2:B4), =C2-B2. Рядом с новым числом подпиши, что это. Не трогай ячейки, о которых не просили. Пустое value очищает ячейку.`,
    messages: [...before, { role: 'user', text: `${table}\n${free}\n\nПросьба: ${ask}` }],
    schema: line({
      cells: list(line({ address: { type: 'string', pattern: '^[A-Z]{1,2}[1-9][0-9]{0,4}$' }, value: { type: 'string' } }), 60),
    }),
    read: parsed<{ cells: { address: string; value: string }[] }>((v) => {
      const operations = v.cells.map(({ address, value }) => {
        const s = value.trim()
        const at = { sheetId: sheet, address }
        if (s.startsWith('=')) return { op: 'set_formula', ...at, formula: formula(s) }
        if (!s) return { op: 'clear_cell', ...at }
        const number = /^-?\d[\d\s]*([.,]\d+)?$/.test(s) ? Number(s.replace(/\s/g, '').replace(',', '.')) : Number.NaN
        return { op: 'set_cell', ...at, value: Number.isNaN(number) ? s : number }
      })
      return [{ name: 'propose_operations', input: { operations, summary: cut(ask, 80) } }]
    }),
  }
}

// ---- презентация ----

function askSlides(ask: string, context: string, before: AgentMessage[]): OwnStep {
  const now = Number(/page (\d+) is currently shown/.exec(context)?.[1] ?? 1)
  const picked = /User selected elements: (.*)/.exec(context)?.[1] ?? ''
  const items: { slide: number; el: string; text: string }[] = []
  let slide = 0
  for (const l of context.split('\n')) {
    const page = /slideIndex=(\d+)/.exec(l)
    if (page) slide = Number(page[1])
    const el = /^\s*- (\S+) \| \S+ \| "(.*)"\s*$/.exec(l)
    if (el) items.push({ slide, el: el[1]!, text: el[2]! })
  }
  const selected = items.filter((i) => i.slide === now - 1 && picked.includes(i.el))
  const intent = intentOf(ask)
  const near = selected.length ? selected : items.filter((i) => i.slide === now - 1)
  const use = intent === 'talk' ? items : near
  let page = -1
  const text = cut(
    use
      .map((i, n) => {
        const head = i.slide === page ? '' : `Слайд ${i.slide + 1}:\n`
        page = i.slide
        return `${head}[${n + 1}] ${i.text}`
      })
      .join('\n'),
  )
  const user = (body: string): AgentMessage[] => [...before, { role: 'user', text: body }]
  if (intent === 'talk' || !use.length)
    return { kind: 'ask', system: BASE, messages: user(`Презентация:\n${text || '(пусто)'}\n\n${ask}`) }
  return {
    kind: 'ask',
    system: `${BASE} Перепиши по просьбе надписи на слайде. Надписи короткие. n: номер надписи в квадратных скобках, text: её новый текст целиком. Верни только те, которых касается просьба.`,
    messages: user(`${text}\n\nПросьба: ${ask}`),
    schema: line({ changes: list(line({ n: { type: 'integer', minimum: 1, maximum: use.length }, text: TEXT }), use.length) }),
    read: parsed<{ changes: { n: number; text: string }[] }>((v) => {
      const code = v.changes
        .filter((c) => use[c.n - 1] && use[c.n - 1]!.text !== c.text)
        .map((c) => `setText(${JSON.stringify(use[c.n - 1]!.el)}, ${JSON.stringify(c.text)});`)
        .join('\n')
      return code ? [{ name: 'execute_slide_script', input: { slideIndex: now - 1, code } }] : []
    }),
  }
}

// ---- шаг разговора ----

/** Прошлая просьба и ответ: чтобы «а теперь короче» было понятно. */
function previous(messages: AgentMessage[], until: number): AgentMessage[] {
  for (let i = until - 1; i > 0; i -= 1) {
    const m = messages[i]!
    if (m.role !== 'assistant' || !m.text || m.toolCalls?.length) continue
    for (let q = i - 1; q >= 0; q -= 1) {
      const u = messages[q]!
      if (u.role === 'user')
        return [
          { role: 'user', text: cut(split(u.text).ask, 300) },
          { role: 'assistant', text: cut(m.text, 600) },
        ]
    }
  }
  return []
}

function done(results: { output: string }[]): OwnStep {
  const sums = results.flatMap((r) => /Formula results: (.*)/.exec(r.output)?.[1] ?? []).join(', ')
  return { kind: 'say', text: `Готово.${sums ? ` ${sums}.` : ''} Вернуть как было: Ctrl+Z.` }
}

export function ownStep(system: string, messages: AgentMessage[], tools: AgentToolDef[]): OwnStep {
  const at = messages.findLastIndex((m) => m.role === 'user')
  const last = messages[at]
  if (last?.role !== 'user') return { kind: 'say', text: 'Напишите, что сделать.' }
  // Просьбы без функций (мастер текстов, доска) офис составил сам, у них свои правила.
  if (!tools.length)
    return { kind: 'ask', system: cut(system, 2500), messages: messages.slice(at).map((m) => (m.role === 'user' ? { role: 'user', text: cut(m.text, 5000) } : m)) }

  const { ask, context } = split(last.text)
  if (intentOf(ask) !== 'talk' && has(ask, LOOKS)) return CANNOT
  const before = previous(messages, at)
  const results = messages.slice(at + 1).flatMap((m) => (m.role === 'tool' ? m.results : []))
  const READS = ['read_blocks', 'read_range', 'aggregate_range', 'read_pages']
  const edits = results.filter((r) => !READS.includes(r.name))
  const failed = edits.find((r) => r.isError)
  if (failed) return { kind: 'say', text: `Не получилось: ${cut(failed.output, 300)}` }
  if (edits.length) return done(edits)

  const tool = (name: string) => tools.some((t) => t.name === name)
  if (tool('propose_operations')) return askSheet(ask, context, before, results)
  if (tool('execute_slide_script')) return askSlides(ask, context, before)

  if (tool('replace_blocks') || tool('read_frontmatter')) {
    const docs = tool('replace_blocks')
    const paper = docs ? DOCS : MARKDOWN
    if (docs) {
      const sel = /Content selected by the user \(blocks (\d+)-(\d+)([^\n]*)\):\n([\s\S]*?)(?:\nSelected text \(\d+ characters\): "([\s\S]*?)"(?=\n|$)|\n\n|$)/.exec(context)
      if (sel) {
        const [from, to] = [Number(sel[1]), Number(sel[2])]
        const words = sel[5]
        const intent = intentOf(ask)
        if (words !== undefined && from === to && intent !== 'talk' && intent !== 'insert' && tool('replace_selection'))
          return {
            kind: 'ask',
            system: `${BASE} Перепиши выделенный текст по просьбе. text: только новый текст вместо выделенного, без пояснений. Если просят удалить, верни пустую строку.`,
            messages: [...before, { role: 'user', text: `Выделено: ${cut(words)}\n\nПросьба: ${ask}` }],
            schema: line({ text: { type: 'string' } }),
            read: parsed<{ text: string }>((v) => [{ name: 'replace_selection', input: { html: html(v.text) } }]),
          }
        const blocks = words !== undefined && intent === 'talk'
          ? [{ from, to, kind: 'текст', text: words }]
          : htmlBlocks(sel[4]!, from, to - from + 1)
        return askPaper(paper, ask, before, blocks, false)
      }
    }
    const count = Number(/^(?:The document has )?(\d+) (?:top-level )?blocks/m.exec(context)?.[1] ?? 0)
    if (!count) return askPaper(paper, ask, before, [], false)
    const [from, to] = range(context, count)
    const read = results.find((r) => r.name === 'read_blocks')
    if (!read)
      return {
        kind: 'call',
        calls: [{ name: 'read_blocks', input: docs ? { startBlockIndex: from, endBlockIndex: to } : { startIndex: from, endIndex: to } }],
      }
    const blocks = (docs ? htmlBlocks : markdownBlocks)(read.output, from, to - from + 1)
    let room = ROOM * 1.2
    const fit = blocks.filter((b) => (room -= b.text.length) > 0)
    if (!fit.length) fit.push({ ...blocks[0]!, text: cut(blocks[0]!.text) })
    return askPaper(paper, ask, before, fit, fit.length < blocks.length || to - from + 1 < count)
  }

  if (tool('read_pages')) {
    const page = Number(/viewing page (\d+)/.exec(context)?.[1] ?? 1)
    const pages = Number(/, (\d+) pages;/.exec(context)?.[1] ?? 1)
    const words = /"""\n([\s\S]*?)\n"""/.exec(context)?.[1]
    if (!results.length && !words)
      return { kind: 'call', calls: [{ name: 'read_pages', input: { start: page, end: Math.min(pages, page + 2) } }] }
    const text = words ?? results.map((r) => r.output).join('\n')
    const part = !words && (pages > 3 || page > 1 || text.length > ROOM)
    return {
      kind: 'ask',
      system: `${BASE} Менять файл PDF ты не умеешь, только отвечать по его тексту.${part ? ` Ты видишь только часть файла, начиная со страницы ${page}, скажи об этом.` : ''}`,
      messages: [...before, { role: 'user', text: `${words ? 'Выделено' : 'Текст'}:\n${cut(text)}\n\n${ask}` }],
    }
  }
  return {
    kind: 'ask',
    system: `${BASE} Менять этот файл ты не умеешь, только отвечать.`,
    messages: [...before, { role: 'user', text: [cut(context, ROOM - 1000), ask].filter(Boolean).join('\n\n') }],
  }
}

export type { AgentToolCall }
