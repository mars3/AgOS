/**
 * AgOS: работа со своей моделью (Qwen 2B, окно 4096 токенов).
 *
 * Просьбы офиса рассчитаны на большие модели: одни правила и функции не помещаются в её окно.
 * Поэтому для неё офис сам читает документ, сам решает по словам просьбы, вопрос это или правка,
 * и просит модель только о тексте. Правки она отдаёт в строгом виде (JSON по схеме), а в вызовы
 * функций офиса их превращает этот файл. Подключённые ИИ работают как в исходной программе.
 */
import type { AgentMessage, AgentToolCall, AgentToolDef } from './types'

import { askSheet } from './agos-sheet'

export const OWN_MODEL = 'own'

export type Json = Record<string, unknown>
export type Call = { name: string; input: Json }

export type OwnStep =
  /** офис сам вызывает свои функции, модель не спрашивает */
  | { kind: 'call'; calls: Call[]; note?: string }
  | { kind: 'say'; text: string }
  /** вопрос модели; со схемой ответ целиком разбирает `read`, он же может спросить ещё раз */
  | { kind: 'ask'; system: string; messages: AgentMessage[]; schema?: Json; read?: (text: string) => OwnStep }

/** Столько букв документа помещается вместе с ответом. */
const ROOM = 4000

export const cut = (s: string, n = ROOM) => (s.length > n ? `${s.slice(0, n)}…` : s)

// Слова просьбы. Начала слов, как в службе ИИ (agent/src/skills.rs).
export const has = (s: string, stems: string) =>
  new RegExp(`(^|[^а-яёa-z])(${stems})`, 'i').test(s.replace(/ё/g, 'е'))
export const INSERT =
  'добав|допиш|допол|продолж|встав|впиш|напиш|напеч|состав|придум|сочин|созда|add |append|write|continue|insert|create|draft'
export const DELETE = 'удал|убер|убра|сотри|стер|очист|вычеркн|delete|remove'
const REPLACE =
  'сократ|сокращ|короч|укорот|перепиш|переписа|переформул|перефраз|исправ|поправ|замен|измен|поменя|перевед|перевест|улучш|сдела|упрост|расшир|разверн|офици|вежлив|заполн|отредакт|оформ|посчита|отсорт|упоряд|подсчита|вычисл|рассчита|сложи|просумм|запиш|постав|shorten|rewrite|rephrase|fix|correct|replace|change|translate|improve|make |simplify|expand|polish|fill|edit|calculate|compute|sum '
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

export const BASE =
  'Ты помощник в офисной программе AgOS. Отвечай на языке просьбы, коротко и простыми словами. Опирайся только на данный текст, ничего не выдумывай.'

/** Просьба и то, что офис добавил к ней сам. */
const CONTEXT =
  /\n\n(?=\[Current state\.|Document block list:|The document is currently blank|Selection-only request|Active sheet:|<deck outline>|## Document state|Current document:|\[Content omitted)/
function split(text: string): { ask: string; context: string } {
  const at = text.search(CONTEXT)
  return at < 0 ? { ask: text.trim(), context: '' } : { ask: text.slice(0, at).trim(), context: text.slice(at).trim() }
}

export const line = (properties: Json): Json => ({
  type: 'object',
  properties,
  required: Object.keys(properties),
  additionalProperties: false,
})
export const list = (items: Json, maxItems: number): Json => ({ type: 'array', items, minItems: 1, maxItems })
export const TEXT: Json = { type: 'string', minLength: 1 }

const LONG: OwnStep = {
  kind: 'say',
  text: 'Не получилось: для своей модели это слишком большой кусок. Выделите часть текста и попросите ещё раз или выберите подключённый ИИ.',
}
/** Ответ по схеме. Оборванный (не хватило места) разобрать нельзя, и правок по нему нет. */
export function parsed<T>(use: (v: T) => Call[]): (text: string) => OwnStep {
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

const ORDINALS = ['перв', 'втор', 'трет', 'четв', 'пят', 'шест', 'седьм', 'восьм', 'девят', 'десят']

/**
 * О каких кусках просьба: «второй абзац», «последний пункт», «заголовок», «3 абзац».
 * Считает офис: маленькая модель путает номера и правит соседнее. undefined: в просьбе не сказано.
 */
export function named(ask: string, kinds: string[]): number[] | undefined {
  const s = ask.toLowerCase().replace(/ё/g, 'е')
  const noun = /(^|[^а-я])(абзац|заголов|пункт|цитат|таблиц)([а-я]*)/.exec(s)
  if (!noun) return undefined
  const kind = { абзац: 'абзац', заголов: 'заголовок', пункт: 'пункт', цитат: 'цитата', таблиц: 'таблица' }[noun[2]!]
  const same = kinds.flatMap((k, i) => (k === kind || (kind === 'пункт' && k === 'список') ? [i] : []))
  const before = s.slice(Math.max(0, noun.index - 25), noun.index + 1)
  const near = `${before} ${/^\s*№?\s*\d+/.exec(s.slice(noun.index + noun[0].length))?.[0] ?? ''}`
  const pick = (i: number | undefined) => (i === undefined ? [] : [i])
  if (/предпоследн/.test(near)) return pick(same.at(-2))
  if (/последн/.test(near)) return pick(same.at(-1))
  const word = ORDINALS.findIndex((o) => new RegExp(`(^|[^а-я])${o}[а-я]*\\s*$`).test(before))
  const digit = Number(/(\d+)(-?[а-я]{1,2})?\s*$/.exec(near)?.[1] ?? 0)
  if (word >= 0 || digit) return pick(same[word >= 0 ? word : digit - 1])
  if (/(все|кажд)[а-я]*\s*$/.test(before)) return same
  // «Заголовок» без номера это первый; «этот абзац» без выделения угадывать нельзя.
  return kind === 'заголовок' && /^(ок|ка|ку|ке)?$/.test(noun[3]!) ? same.slice(0, 1) : undefined
}

const TRANSLATE = 'перевед|перевест|translate'
/** Правило «отвечай на языке просьбы» мешает переводу: просят по-русски, а нужен другой язык. */
const editor = (ask: string) => {
  if (!has(ask, TRANSLATE)) return `${BASE}${hint(ask)}`
  const to = language(ask)
  return `Ты переводчик. Переведи текст на язык, который назван в просьбе${to ? `: ${to.name}` : ''}. Переведи каждое слово, ничего не пропускай и не добавляй.`
}

const LANGUAGES: [string, string][] = [
  ['английск', 'English'], ['немецк', 'German'], ['французск', 'French'], ['испанск', 'Spanish'], ['итальянск', 'Italian'], ['португальск', 'Portuguese'],
  ['турецк', 'Turkish'], ['китайск', 'Chinese'], ['японск', 'Japanese'], ['корейск', 'Korean'], ['арабск', 'Arabic'], ['польск', 'Polish'],
  ['русск', 'Russian'], ['казахск', 'Kazakh'], ['украинск', 'Ukrainian'], ['киргизск|кыргызск', 'Kyrgyz'],
]
const CYRILLIC = ['Russian', 'Kazakh', 'Ukrainian', 'Kyrgyz']

/** На какой язык переводить. `foreign`: кириллицы в переводе быть не должно. */
export function language(ask: string): { name: string; foreign: boolean } | undefined {
  const s = ask.toLowerCase()
  const name =
    LANGUAGES.find(([stem]) => new RegExp(`(^|[^а-яё])(на|по)[ -]+(${stem})`).test(s))?.[1] ??
    LANGUAGES.find(([, n]) => new RegExp(`\\b(in)?to ${n}\\b`, 'i').test(s))?.[1]
  return name ? { name, foreign: !CYRILLIC.includes(name) } : undefined
}

const letters = (s: string, re: RegExp) => s.match(re)?.length ?? 0
const cyrillic = (s: string) => letters(s, /[а-яёәғқңөұүһі]/gi)
/** Число пропало, а вместо него появилось другое: 120 поставок стали 125. «Два дня» и «2 days» можно. */
export function spoiled(was: string, now: string): boolean {
  const numbers = (s: string): string[] => s.replace(/(\d)[.,\s](?=\d{3}(?!\d))/g, '$1').match(/\d+/g) ?? []
  const [a, b] = [numbers(was), numbers(now)]
  return a.some((n) => !b.includes(n)) && b.some((n) => !a.includes(n))
}
const SAME = 'Не получилось: своя модель не справилась с этим текстом, он остался как был. Попросите другими словами или выберите подключённый ИИ.'

interface Change {
  n: number
  text: string
}

/**
 * Правка кусков текста `old` (номера с единицы). Своя модель иногда возвращает текст как был,
 * чаще всего при переводе. Тогда спрашиваем ещё раз иначе и только о том, что не изменилось,
 * а если не вышло и это, говорим прямо. `single`: кусок один, модель отдаёт просто текст.
 */
function rewrite(
  ask: string,
  old: string[],
  single: boolean,
  first: { system: string; messages: AgentMessage[] },
  apply: (changes: Change[]) => Call[],
): OwnStep {
  const to = has(ask, TRANSLATE) ? language(ask) : undefined
  // «Переведи слово …»: остальное и не должно меняться.
  const all = to?.foreign && !has(ask, 'слов[оа]|фраз')
  type Got = Map<number, string>
  const left = (got: Got) => old.flatMap((t, i) => (!got.has(i + 1) && (all ? cyrillic(t) : /\p{L}/u.test(t)) ? [i + 1] : []))
  const again = (got: Got): OwnStep => {
    const rest = left(got)
    const one = rest.length === 1
    const body = one ? old[rest[0]! - 1]! : rest.map((n) => `[${n}] ${old[n - 1]}`).join('\n')
    const form = one ? 'text: только новый текст, без пояснений.' : 'n: номер куска в квадратных скобках, text: его новый текст целиком, без номера и пояснений.'
    const nudge = to
      ? // Просьба целиком по-английски: русские пояснения модель принимает за текст и переводит их.
        { system: `You are a translator. Reply with the ${to.name} translation.`, text: one ? `How do you say this in ${to.name}: "${body}"` : `Text:\n${body}\n\nTranslate this text into ${to.name}.` }
      : { system: `${editor(ask)} Исходный текст не подходит, его нужно изменить по просьбе. ${form}`, text: `Текст:\n${body}\n\nПросьба: ${ask}` }
    return step(nudge.system, [{ role: 'user', text: nudge.text }], rest, got)
  }
  /** `where`: о каких кусках вопрос. Один кусок модель отдаёт просто текстом, иначе она делит его на части. */
  const step = (system: string, messages: AgentMessage[], where: number[], before?: Got): OwnStep => {
    const one = before ? where.length === 1 : single
    // Во второй раз язык назван и в самом ответе: {"English": "…"}.
    const key = before && to ? to.name : 'text'
    return {
      kind: 'ask',
      system,
      messages,
      schema: one
        ? line({ [key]: TEXT })
        : line({ changes: list(line({ n: before ? { type: 'integer', enum: where } : { type: 'integer', minimum: 1, maximum: old.length }, text: TEXT }), where.length) }),
      read: (reply) => {
        const got: Got = new Map(before)
        let changes: Change[] = []
        try {
          const v = JSON.parse(reply) as Record<string, string> & { changes: Change[] }
          changes = one ? [{ n: where[0]!, text: v[key]! }] : v.changes
        } catch {
          if (!got.size) return LONG
        }
        for (const { n, text } of changes) {
          const was = old[n - 1]
          if (was === undefined || !where.includes(n) || text.replace(/^[«"]([^»"]*)[»"]$/, '$1').trim() === was.trim()) continue
          if (to?.foreign && cyrillic(was) && cyrillic(text) > letters(text, /\p{L}/gu) / 2) continue
          if (to && spoiled(was, text)) continue
          got.set(n, text)
        }
        const rest = left(got).length
        if (!before && (all ? rest : rest && !got.size && !has(ask, 'исправ|поправ|fix|correct'))) return again(got)
        if (!got.size) return { kind: 'say', text: rest && !has(ask, 'исправ|поправ|fix|correct') ? SAME : 'Менять здесь нечего.' }
        const calls = apply([...got].map(([n, text]) => ({ n, text })))
        return all && rest ? { kind: 'call', calls, note: 'Своя модель перевела не всё, часть текста осталась как была. ' } : { kind: 'call', calls }
      },
    }
  }
  const every = old.map((_, i) => i + 1)
  // Короткий кусок с просьбой по-русски модель часто возвращает без перевода.
  if (single && to)
    return step('You are a translator.', [{ role: 'user', text: `Translate into ${to.name}: "${old[0]}"` }], every)
  return step(first.system, first.messages, every)
}

/** Маленькой модели «короче» и «исправь» нужно пояснить. */
function hint(ask: string): string {
  if (has(ask, 'сократ|сокращ|короч|укорот|shorten')) return ' Оставь главное: новый текст примерно вдвое короче.'
  if (has(ask, 'исправ|поправ|fix|correct')) return ' Исправь ошибки и знаки препинания, остальное не меняй.'
  return ''
}

const NOWHERE: OwnStep = { kind: 'say', text: 'Не нашёл это место в документе. Выделите нужный текст и попросите ещё раз.' }
const FAR: OwnStep = {
  kind: 'say',
  text: 'Документ длинный, своя модель видит только его часть. Выделите нужный текст и попросите ещё раз.',
}

function askPaper(paper: Paper, ask: string, before: AgentMessage[], blocks: Block[], part: boolean, count: number): OwnStep {
  const intent = intentOf(ask)
  const text = shown(blocks)
  const about = part ? 'Часть документа' : 'Документ'
  const user = (body: string): AgentMessage[] => [...before, { role: 'user', text: body }]
  if (intent === 'talk') {
    const note = part ? ' Ты видишь только часть документа, скажи об этом.' : ''
    return { kind: 'ask', system: BASE + note, messages: user(`${about}:\n${text || '(пусто)'}\n\n${ask}`) }
  }
  const place = named(ask, blocks.map((b) => b.kind))
  if (place && part && (intent !== 'insert' || has(ask, 'после'))) return FAR
  if (intent === 'insert' || !blocks.length) {
    const after = has(ask, 'в начал|в самое начал') ? -1 : has(ask, 'после') && place?.length ? blocks[place[0]!]!.to : count - 1
    return {
      kind: 'ask',
      system: `${BASE} Напиши новый текст для документа по просьбе. text: только новый текст, без пояснений и без того, что в документе уже есть.`,
      messages: user(`${about}:\n${text || '(пусто)'}\n\nПросьба: ${ask}`),
      schema: line({ text: TEXT }),
      read: parsed<{ text: string }>((v) => {
        // Модель любит переписать весь документ и дописать к нему новое: старое отбрасываем.
        const known = blocks.map((b) => b.text).join('\n')
        const fresh = v.text
          .split('\n')
          .map((l) => l.split(/(?<=[.!?])\s+/).filter((s) => s.length < 8 || !known.includes(s.replace(/[.!?]+$/, ''))).join(' '))
          .join('\n')
          .trim()
        return fresh ? [paper.insert(after, fresh)] : []
      }),
    }
  }
  if (place && !place.length) return NOWHERE
  const n = (max: number): Json => ({ type: 'integer', minimum: 1, maximum: max })
  if (intent === 'delete') {
    // С конца: номера ещё не удалённых кусков остаются верными.
    if (place) return { kind: 'call', calls: place.reverse().map((i) => paper.remove(blocks[i]!)) }
    return {
      kind: 'ask',
      system: `${BASE} Выбери один кусок документа, который человек просит удалить. n: его номер в квадратных скобках.`,
      messages: user(`${about}:\n${text}\n\nПросьба: ${ask}`),
      schema: line({ n: n(blocks.length) }),
      read: parsed<{ n: number }>((v) => (blocks[v.n - 1] ? [paper.remove(blocks[v.n - 1]!)] : [])),
    }
  }
  // Заголовки меняются, только если о них сказано или меняется весь текст.
  const whole = has(ask, `${TRANSLATE}|исправ|fix`)
  const use = place?.map((i) => blocks[i]!) ?? blocks.filter((b) => whole || b.kind !== 'заголовок')
  if (!use.length) return NOWHERE
  if (use.length === 1) {
    const b = use[0]!
    return rewrite(
      ask,
      [b.text],
      true,
      { system: `${editor(ask)} text: только новый текст, без пояснений.`, messages: user(`Текст (${b.kind}):\n${b.text}\n\nПросьба: ${ask}`) },
      ([c]) => [paper.replace(b, c!.text)],
    )
  }
  return rewrite(
    ask,
    use.map((b) => b.text),
    false,
    {
      system: `${editor(ask)} Текст разбит на куски. Верни только те куски, которых касается просьба. n: номер куска в квадратных скобках, text: его новый текст целиком, без номера и пояснений.`,
      messages: user(`${about}:\n${shown(use)}\n\nПросьба: ${ask}`),
    },
    // С конца: номера остальных кусков остаются верными.
    (changes) => changes.sort((a, b) => b.n - a.n).map((c) => paper.replace(use[c.n - 1]!, c.text)),
  )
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
  const here = items.filter((i) => i.slide === now - 1)
  const near = selected.length ? selected : has(ask, 'заголовок|заголовка|название|title') ? here.slice(0, 1) : here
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
  return rewrite(
    ask,
    use.map((i) => i.text),
    false,
    {
      system: `${editor(ask)} Это надписи на слайде. Надписи короткие. n: номер надписи в квадратных скобках, text: её новый текст целиком. Верни только те, которых касается просьба.`,
      messages: user(`${text}\n\nПросьба: ${ask}`),
    },
    (changes) => {
      const code = changes.map((c) => `setText(${JSON.stringify(use[c.n - 1]!.el)}, ${JSON.stringify(c.text)});`).join('\n')
      return [{ name: 'execute_slide_script', input: { slideIndex: now - 1, code } }]
    },
  )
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
  const at = messages.map((m) => m.role).lastIndexOf('user')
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
  if (tool('propose_operations')) return askSheet(ask, context, before, results, intentOf(ask) === 'talk')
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
        if (words !== undefined && intent === 'delete' && from === to && tool('replace_selection'))
          return { kind: 'call', calls: [{ name: 'replace_selection', input: { html: '' } }] }
        if (words !== undefined && from === to && intent !== 'talk' && intent !== 'insert' && tool('replace_selection'))
          return rewrite(
            ask,
            [cut(words)],
            true,
            {
              system: `${editor(ask)} text: только новый текст, без пояснений.`,
              messages: [...before, { role: 'user', text: `${ask.replace(/[.!:]+$/, '')}: «${cut(words)}»` }],
            },
            ([c]) => [{ name: 'replace_selection', input: { html: html(c!.text.replace(/^«([^»]*)»$/, '$1')) } }],
          )
        const blocks = words !== undefined && intent === 'talk'
          ? [{ from, to, kind: 'текст', text: words }]
          : htmlBlocks(sel[4]!, from, to - from + 1)
        return askPaper(paper, ask, before, blocks, false, to + 1)
      }
    }
    const count = Number(/^(?:The document has )?(\d+) (?:top-level )?blocks/m.exec(context)?.[1] ?? 0)
    if (!count) return askPaper(paper, ask, before, [], false, 0)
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
    return askPaper(paper, ask, before, fit, fit.length < blocks.length || to - from + 1 < count, count)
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
