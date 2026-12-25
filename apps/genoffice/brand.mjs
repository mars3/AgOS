// Названия и цвета офиса: brand.mjs <исходники> <style/agos.css>.
// GenOffice и Genspark это чужие знаки, на экране их нет (docs/adr/0028-office.md).
import { readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join, relative } from 'node:path'

const [src, style] = process.argv.slice(2)
const agos = Object.fromEntries(
  [...readFileSync(style, 'utf8').matchAll(/--agos-([a-z-]+): (#[0-9a-f]{6});/g)].map((m) => [m[1], m[2]]),
)

// Вместо знака Genspark четырёхлучевая звезда в той же рамке.
const STAR = 'M65 6C71 45 85 59 124 65C85 71 71 85 65 124C59 85 45 71 6 65C45 59 59 45 65 6Z'

const text = (s, file) => {
  s = s.replace(/^.*[а-яё].*$/gim, (l) => l.replace(/\bGenOffice\b/g, 'Офис').replace(/\bGenspark\b/g, 'Помощник'))
  s = s.replace(/"M105\.115 0H24\.6428[^"]*"/g, `"${STAR}"`)
  if (!file.startsWith('apps/')) return s
  s = s
    .replace(/<title>GenOffice[^<]*</g, '<title>Офис<')
    .replace(/title: 'GenOffice'/g, "title: 'Офис'")
    .replace(/^(\s*)Genspark$/gm, '$1Помощник')
    .replace(/(>|="|: ')Genspark(?=<|"|')/g, '$1Помощник')
    // Кнопок «свернуть» и «закрыть» у окон AgOS нет, они в полосе экрана.
    .replace(/^ *titleBarOverlay: \{ color: '#ffffff'.*\n/m, '')
    .replace(/WHITEBOARD_NAME = '[^']*'/, "WHITEBOARD_NAME = 'Доска'")
  // Имя автора пометок, которое остаётся в файле PDF.
  return file.startsWith('apps/pdf/') ? s.replaceAll("'GenOffice'", "'AgOS'") : s
}

// Серые и синие исходной тёмной темы: к какому цвету AgOS они ближе всего по смыслу.
const COLORS = {
  bar: ['1a1a1a', '1e1e1e', '1f2020', '232323', '252525'],
  surface: ['2a2a2a', '2b2b2b', '2b2b2e', '2a2a3a'],
  'surface-hover': ['333', '333333'],
  line: ['3a3a3a', '3c3c3c', '444', '444444'],
  'surface-selected': ['454545', '424244', '4a4a4a'],
  text: ['e4e4e4', 'f9f9f9'],
  muted: ['a0a0a0', '949494', '8a8a8a', 'c7c7c7', 'c2c2c2', 'a9a9a9', 'b0b0c0', 'b8bbbf', '666'],
  accent: ['4a9eff', '3f99ff'],
  'accent-hover': ['5ba5ff'],
}
const color = Object.fromEntries(Object.entries(COLORS).flatMap(([to, from]) => from.map((c) => [`#${c}`, agos[to]])))
if (Object.values(color).includes(undefined)) throw new Error('в style/agos.css нет нужного цвета')

// У каждого вида документа свой цвет: синий, зелёный, оранжевый. Синий Word остаётся синим.
const BLUE = [...COLORS.accent, ...COLORS['accent-hover']].map((c) => `#${c}`)

const dark = (css, file) => {
  const own = file.startsWith('apps/docs/') ? BLUE : []
  let depth = 0
  let from = 0
  return css
    .split('\n')
    .map((l) => {
      if (!from && !/^\s*\/?\*/.test(l) && /data-theme='dark'\]|prefers-color-scheme: dark/.test(l)) from = depth + 1
      depth += l.split('{').length - l.split('}').length
      const inside = from > 0
      if (depth < from && l.includes('}')) from = 0
      // Цвета значков обозначают предметы, а не состояние.
      if (!inside || l.includes('--wd-ico-')) return l
      return l
        .replace(/#[0-9a-f]{3,6}\b/gi, (c) => (own.includes(c.toLowerCase()) ? c : (color[c.toLowerCase()] ?? c)))
        .replace(/(--(accent|color-ai-action)-text: )#ffffff/, `$1${agos['on-accent']}`)
        .replace(/(--accent-soft: )#\w+/, `$1${agos['surface-selected']}`)
        .replace('rgb(74 158 255 / 40%)', `color-mix(in srgb, ${agos.accent} 40%, transparent)`)
    })
    .join('\n')
}

for (const top of ['apps', 'packages'])
  for (const e of readdirSync(join(src, top), { recursive: true, withFileTypes: true })) {
    const path = join(e.parentPath, e.name)
    const file = relative(src, path)
    if (!e.isFile() || !/^[a-z]+\/[^/]+\/src\//.test(file) || /node_modules|\.test\./.test(file)) continue
    const edit = /\.(ts|tsx|html|md)$/.test(file) ? text : file.endsWith('.css') ? dark : undefined
    if (!edit) continue
    const was = readFileSync(path, 'utf8')
    const now = edit(was, file)
    if (now !== was) writeFileSync(path, now)
  }

const main = join(src, 'apps/shell/src/main/window-background.ts')
writeFileSync(main, readFileSync(main, 'utf8').replace('#1e1e1e', agos.bar))
const pkg = join(src, 'apps/shell/package.json')
writeFileSync(pkg, readFileSync(pkg, 'utf8').replace('"genoffice.desktop"', '"agos-office.desktop"'))
