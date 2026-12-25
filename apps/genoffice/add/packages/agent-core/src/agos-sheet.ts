/**
 * AgOS: своя модель и таблица. Маленькая модель ошибается в адресах и пишет поверх чужих чисел,
 * поэтому куда писать и что складывать решает офис, а у модели остаются слова и значения.
 */
import { BASE, cut, DELETE, has, INSERT, line, list, parsed, TEXT, type Call, type Json, type OwnStep } from './agos-own'
import type { AgentMessage } from './types'

const MAX_ROWS = 40

const letters = (n: number): string =>
  (n > 26 ? letters(Math.floor((n - 1) / 26)) : '') + String.fromCharCode(65 + ((n - 1) % 26))
const column = (s: string) => [...s].reduce((n, c) => n * 26 + c.charCodeAt(0) - 64, 0)
const RUSSIAN: Record<string, string> = {
  СУММ: 'SUM',
  СРЗНАЧ: 'AVERAGE',
  МАКС: 'MAX',
  МИН: 'MIN',
  СЧЁТ: 'COUNT',
  СЧЕТ: 'COUNT',
  ЕСЛИ: 'IF',
  ОКРУГЛ: 'ROUND',
}
export const formula = (s: string) =>
  s
    .replace(/[А-ЯЁ]+(?=\()/g, (w) => RUSSIAN[w] ?? w)
    .replace(/;/g, ',')
    .trim()

const numeric = (s: string | undefined) => s !== undefined && s !== '' && !Number.isNaN(Number(s))
/** Число из ответа модели: «1 500,5» это 1500.5. */
const value = (s: string): string | number => {
  const plain = s.trim()
  return /^-?\d[\d\s]*([.,]\d+)?$/.test(plain) ? Number(plain.replace(/\s/g, '').replace(',', '.')) : plain
}

interface Col {
  letter: string
  name: string
  number: boolean
}

/** Столбцы, названные в просьбе, по порядку: «по январю» это столбец «Январь». */
export function mentioned(ask: string, names: string[]): number[] {
  const plain = (s: string) => s.toLowerCase().replace(/ё/g, 'е')
  const found = new Set<number>()
  for (const word of plain(ask).match(/[а-яa-z]{3,}/g) ?? []) {
    let best = -1
    let most = 0
    names.forEach((name, i) => {
      for (const part of plain(name).match(/[а-яa-z]{3,}/g) ?? []) {
        let same = 0
        while (same < word.length && word[same] === part[same]) same += 1
        const short = Math.min(word.length, part.length)
        if (same >= Math.max(2, short - 1) && Math.abs(word.length - part.length) <= 3 && same > most) {
          best = i
          most = same
        }
      }
    })
    if (best >= 0) found.add(best)
  }
  return [...found]
}

const TOTALS: [stems: string, fn: string, label: string][] = [
  ['средн|average', 'AVERAGE', 'Среднее'],
  ['максим|наибольш|max', 'MAX', 'Максимум'],
  ['миним|наименьш|min', 'MIN', 'Минимум'],
  ['итог|сумм|сложи|просумм|всего|посчита|подсчита|total|sum', 'SUM', 'Итого'],
]
const COLUMN = 'столб|колонк|разниц|процент|прирост|column'

export function askSheet(
  ask: string,
  context: string,
  before: AgentMessage[],
  results: { name: string; output: string }[],
  talk: boolean,
): OwnStep {
  const sheetId = /Active sheet: .*\(id=([^,)]+)/.exec(context)?.[1] ?? ''
  const area = /data area: ([A-Z]+)(\d+)(?::([A-Z]+)(\d+))?/.exec(context)
  const right = column(area?.[3] ?? area?.[1] ?? 'A')
  const bottom = Number(area?.[4] ?? area?.[2] ?? 0)
  const user = (body: string): AgentMessage[] => [...before, { role: 'user', text: body }]
  const write = (operations: Json[]): Call[] =>
    operations.length ? [{ name: 'propose_operations', input: { operations, summary: cut(ask, 80) } }] : []
  const set = (address: string, v: string | number): Json =>
    typeof v === 'string' && v.startsWith('=')
      ? { op: 'set_formula', sheetId, address, formula: formula(v) }
      : { op: 'set_cell', sheetId, address, value: v }

  if (!area) {
    if (talk) return { kind: 'ask', system: BASE, messages: user(`Таблица пустая.\n\n${ask}`) }
    return {
      kind: 'ask',
      system: `${BASE} Составь таблицу по просьбе. columns: названия столбцов, rows: строки, в каждой столько значений, сколько столбцов. Каждый предмет в своей строке, в ячейке с числом только число. Например: columns ["Товар", "Цена, тенге"], rows [["Чай", "300"], ["Сахар", "450"]]. Чего человек не сказал, оставь пустой строкой.`,
      messages: user(`Просьба: ${ask}`),
      schema: line({
        columns: list(TEXT, 8),
        rows: list({ type: 'array', items: { type: 'string' }, minItems: 1, maxItems: 8 }, 25),
      }),
      read: parsed<{ columns: string[]; rows: string[][] }>((v) =>
        write(
          [v.columns, ...v.rows].flatMap((cells, r) =>
            cells.slice(0, v.columns.length).flatMap((c, i) => (c.trim() ? [set(`${letters(i + 1)}${r + 1}`, value(c))] : [])),
          ),
        ),
      ),
    }
  }
  if (!results.length) {
    const calls: Call[] = [
      { name: 'read_range', input: { range: `A1:${letters(Math.min(right, 12))}${Math.min(bottom, MAX_ROWS)}` } },
    ]
    // Складывать модель не умеет, итоги по столбцам считает офис.
    for (let c = 1; c <= Math.min(right, 8); c += 1)
      calls.push({ name: 'aggregate_range', input: { range: `${letters(c)}1:${letters(c)}${bottom}`, topValues: 0 } })
    return { kind: 'call', calls }
  }

  const grid = results.find((r) => r.name === 'read_range')?.output.replace(/^Read metadata[^\n]*\n/, '') ?? ''
  const rows = grid
    .split('\n')
    .slice(1)
    .map((l) => l.split('\t'))
    .filter((r) => numeric(r[0]))
    .map(([n, ...cells]) => ({ n: Number(n), cells }))
  const top = rows.find((r) => r.cells.some(Boolean))
  const head = top && !top.cells.some(numeric) ? top : undefined
  const data = rows.filter((r) => r !== head && (!head || r.n > head.n) && r.cells.some(Boolean))
  const cols: Col[] = Array.from({ length: Math.min(right, 12) }, (_, i) => ({
    letter: letters(i + 1),
    name: head?.cells[i] || `Столбец ${letters(i + 1)}`,
    number: data.some((r) => numeric(r.cells[i])),
  }))
  const label = (r: { cells: string[] }) => r.cells.find((c) => c && !numeric(c)) ?? ''
  const first = data[0]?.n ?? bottom + 1

  if (talk) {
    const where = (i: number, v: string) => {
      const name = data.find((r) => Number(r.cells[i]) === Number(v))
      return name && label(name) ? ` (${label(name)})` : ''
    }
    const totals = results
      .filter((r) => r.name === 'aggregate_range')
      .flatMap((r) => {
        const m = /Statistics for ([A-Z]+)\d[\s\S]*numeric cells: (\d+), sum: (\S+), average: (\S+), min: (\S+), max: (\S+)/.exec(r.output)
        if (!m || m[2] === '0') return []
        const i = column(m[1]!) - 1
        const [sum, mean, min, max] = m.slice(3).map((s) => s.replace(/,(?=\d{3})/g, '').replace(/,$/, '')) as [string, string, string, string]
        return [`${cols[i]?.name}: сумма ${sum}, среднее ${mean}, меньше всего ${min}${where(i, min)}, больше всего ${max}${where(i, max)}`]
      })
    return {
      kind: 'ask',
      system: `${BASE} Сам не складывай и не сравнивай: бери готовые числа из «Посчитано».`,
      messages: user(
        [
          `Таблица${bottom > MAX_ROWS ? `, первые ${MAX_ROWS} строк из ${bottom}` : ''}:`,
          cut([cols.map((c) => c.name), ...data.map((r) => r.cells)].map((r) => r.join(' | ')).join('\n')),
          ...(totals.length ? ['Посчитано по всей таблице:', ...totals] : []),
          '',
          ask,
        ].join('\n'),
      ),
    }
  }

  const about = mentioned(ask, cols.map((c) => c.name))
  // Строка «Итого» не данные: её не складывают, а обновляют.
  const last = data.at(-1)
  const old = last && /^(итог|всего|total)/i.test(label(last)) && last.n === bottom ? last : undefined
  const end = old ? bottom - 1 : bottom

  if (has(ask, 'отсорт|упоряд|sort')) {
    const by = cols[about[0] ?? -1]
    if (!by) return { kind: 'say', text: 'По какому столбцу сортировать? Напишите его название.' }
    const order = has(ask, 'убыв|от больш|от наибольш|от я|desc') ? 'desc' : 'asc'
    const range = `A${first}:${letters(right)}${end}`
    return {
      kind: 'call',
      calls: write([{ op: 'sort_range', sheetId, range, byColumn: by.letter, order, hasHeader: false }]),
    }
  }

  const ROWS = data.filter((r) => r !== old).map((r) => `${r.n}. ${label(r) || r.cells.filter(Boolean).join(' ')}`)
  const pick = (names: string[]): Json => ({ type: 'string', enum: names })

  if (has(ask, DELETE)) {
    if (has(ask, 'столб|колонк|column')) {
      const c = cols[about[0] ?? -1]
      return c
        ? { kind: 'call', calls: write([{ op: 'delete_cols', sheetId, column: c.letter, count: 1 }]) }
        : { kind: 'say', text: 'Какой столбец удалить? Напишите его название.' }
    }
    const remove = (n: number) => write([{ op: 'delete_rows', sheetId, row: n, count: 1 }])
    const hit = mentioned(ask, ROWS)
    if (hit.length === 1) return { kind: 'call', calls: remove(Number.parseInt(ROWS[hit[0]!]!, 10)) }
    if (has(ask, 'последн') && last) return { kind: 'call', calls: remove(last.n) }
    return { kind: 'say', text: 'Какую строку удалить? Напишите, как она называется.' }
  }

  if (has(ask, COLUMN)) {
    const next = letters(right + 1)
    const fill = (title: string, f: string): Call[] => {
      const at = (n: number) => formula(f).replace(/([A-Z]{1,2})(\d+)/g, (m, c: string, r: string) => (Number(r) === first ? `${c}${n}` : m))
      const cells = Array.from({ length: Math.min(end - first + 1, 500) }, (_, i) => set(`${next}${first + i}`, at(first + i)))
      return write([...(head ? [set(`${next}${head.n}`, title)] : []), ...cells])
    }
    const numbers = cols.filter((c) => c.number)
    const pair = about.map((i) => cols[i]!).filter((c) => c.number)
    if (has(ask, 'разниц') && pair.length === 2)
      return { kind: 'call', calls: fill('Разница', `=${pair[0]!.letter}${first}-${pair[1]!.letter}${first}`) }
    if (has(ask, 'сумм|итог') && numbers.length > 1)
      return { kind: 'call', calls: fill('Итого', `=SUM(${numbers[0]!.letter}${first}:${numbers.at(-1)!.letter}${first})`) }
    if (!numbers.length || !data[0]) return { kind: 'say', text: 'В таблице нет чисел, считать нечего.' }
    return {
      kind: 'ask',
      system: `${BASE} В таблицу добавляется столбец с формулой. title: короткое название столбца. formula: формула только для строки ${first}, она начинается со знака = и берёт ячейки этой строки, например =${numbers[0]!.letter}${first}*2.`,
      messages: user(
        `Строка ${first}:\n${cols.map((c, i) => `${c.letter}${first} (${c.name}) = ${data[0]!.cells[i] ?? ''}`).join('\n')}\n\nПросьба: ${ask}`,
      ),
      schema: line({ title: TEXT, formula: { type: 'string', pattern: '^=[A-Z0-9(][A-Z0-9+*/(),. -]*$' } }),
      read: parsed<{ title: string; formula: string }>((v) =>
        // Формула без ячеек этой строки ничего не считает.
        new RegExp(`[A-Z]${first}(?!\\d)`).test(v.formula) ? fill(v.title, v.formula) : [],
      ),
    }
  }

  const total = has(ask, 'нов[а-я]+ строк|строку с|строку:') ? undefined : TOTALS.find(([stems]) => has(ask, stems))
  if (total) {
    const [, fn, name] = total
    const wanted = about.map((i) => cols[i]!).filter((c) => c.number)
    const use = wanted.length ? wanted : cols.filter((c) => c.number)
    if (!use.length) return { kind: 'say', text: 'В таблице нет чисел, считать нечего.' }
    const row = old && fn === 'SUM' ? old.n : bottom + 1
    const free = cols.find((c) => !c.number)
    return {
      kind: 'call',
      calls: write([
        ...(free ? [set(`${free.letter}${row}`, name)] : []),
        ...use.map((c) => set(`${c.letter}${row}`, `=${fn}(${c.letter}${first}:${c.letter}${end})`)),
      ]),
    }
  }

  if (has(ask, INSERT) || has(ask, 'запиш|нов[а-я]+ строк')) {
    const keys = cols.map((c, i) => (cols.findIndex((o) => o.name === c.name) === i ? c.name : `${c.name} ${c.letter}`))
    return {
      kind: 'ask',
      system: `${BASE} Заполни одну новую строку таблицы по просьбе. Бери только то, что сказал человек, остальное null.`,
      messages: user(`Пример строки: ${JSON.stringify(Object.fromEntries(keys.map((k, i) => [k, data.at(-1)?.cells[i] ?? ''])))}\n\nПросьба: ${ask}`),
      schema: line(Object.fromEntries(keys.map((k, i) => [k, { type: [cols[i]!.number ? 'number' : 'string', 'null'] }]))),
      read: parsed<Record<string, string | number | null>>((v) => {
        const row = old ? old.n : bottom + 1
        const cells = keys.flatMap((k, i) => {
          const c = v[k]
          return c === null || c === undefined || c === '' ? [] : [set(`${letters(i + 1)}${row}`, c)]
        })
        if (!old || !cells.length) return write(cells)
        // Новая строка встаёт перед «Итого», и итог считает уже вместе с ней.
        const sums = cols.flatMap((c, i) =>
          numeric(old.cells[i]) ? [set(`${c.letter}${row + 1}`, `=SUM(${c.letter}${first}:${c.letter}${row})`)] : [],
        )
        return [...write([{ op: 'insert_rows', sheetId, row, count: 1 }]), ...write([...cells, ...sums])]
      }),
    }
  }

  const title = 'Названия столбцов'
  // Названные строка и столбец известны заранее: выбирать другие модели не даём.
  const renamed = has(ask, 'переимен|назван|перевед|translate')
  const rowHit = mentioned(ask, ROWS)
  const colHit = about.length ? about.map((i) => cols[i]!) : renamed ? cols : cols.filter((c) => c.number)
  const names = (colHit.length ? colHit : cols).map((c) => `${c.letter}. ${c.name}`)
  const places = rowHit.length ? rowHit.map((i) => ROWS[i]!) : renamed && head ? [title, ...ROWS] : ROWS
  if (!places.length) return { kind: 'say', text: 'Не понял, что изменить. Назовите строку и столбец.' }
  return {
    kind: 'ask',
    system: `${BASE} Человек просит изменить ячейки таблицы. Верни только те ячейки, о которых он сказал. row: строка, column: столбец, value: новое значение.`,
    messages: user(
      `Таблица:\n${cut([['', ...cols.map((c) => c.name)], ...data.map((r) => [`${r.n}.`, ...r.cells])].map((r) => r.join(' | ')).join('\n'))}\n\nПросьба: ${ask}`,
    ),
    schema: line({ changes: list(line({ row: pick(places), column: pick(names), value: TEXT }), 8) }),
    read: parsed<{ changes: { row: string; column: string; value: string }[] }>((v) =>
      write(
        v.changes.flatMap((c) => {
          const n = c.row === title ? head!.n : Number.parseInt(c.row, 10)
          const letter = c.column.split('.')[0]!
          const now = rows.find((r) => r.n === n)?.cells[column(letter) - 1] ?? ''
          return String(value(c.value)) === now ? [] : [set(`${letter}${n}`, value(c.value))]
        }),
      ),
    ),
  }
}
