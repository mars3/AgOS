/**
 * AgOS: офис закрыт в песочнице, поэтому открыть «Агенты», ссылку или папку сам не может.
 * Он пишет просьбу в канал, а выполняет её запускающий сценарий снаружи (apps/genoffice/agos-office).
 */
import { closeSync, constants, openSync, statSync, writeSync } from 'node:fs'
import { cp, mkdir, rename, rm, writeFile } from 'node:fs/promises'
import { homedir } from 'node:os'
import { basename, dirname, extname, join, resolve } from 'node:path'
import { dialog, shell, type BaseWindow, type SaveDialogOptions } from 'electron'

function ask(line: string): void {
  const pipe = process.env.AGOS_OUTSIDE
  // Длинная строка в канал не уходит целиком.
  if (!pipe || line.includes('\n') || Buffer.byteLength(line) > 4000) return
  try {
    const fd = openSync(pipe, constants.O_WRONLY | constants.O_NONBLOCK)
    writeSync(fd, `${line}\n`)
    closeSync(fd)
  } catch (error) {
    console.warn('[agos] просьба не передана:', error)
  }
}

const folder = (path: string): void => ask(`folder ${path}`)

export const openAgents = (): void => ask('agents')

/** В Linux Electron молча пишет поверх файла с тем же именем, если не попросить его спросить. */
const save = dialog.showSaveDialog.bind(dialog) as (
  ...args: [BaseWindow, SaveDialogOptions] | [SaveDialogOptions]
) => ReturnType<typeof dialog.showSaveDialog>
dialog.showSaveDialog = (first: BaseWindow | SaveDialogOptions, second?: SaveDialogOptions) => {
  const options = second ?? (first as SaveDialogOptions)
  const careful: SaveDialogOptions = {
    ...options,
    properties: [...(options.properties ?? []), 'showOverwriteConfirmation'],
  }
  return second ? save(first as BaseWindow, careful) : save(careful)
}

shell.openExternal = async (url) => {
  const { protocol, href } = new URL(url)
  if (/^https?:$/.test(protocol)) ask(`url ${href}`)
}

shell.showItemInFolder = (path) => folder(dirname(resolve(path)))

shell.openPath = async (path) => {
  try {
    folder(statSync(path).isDirectory() ? path : dirname(path))
    return ''
  } catch (error) {
    return String(error)
  }
}

/** Та же корзина, что в «Файлах». Своей у Electron без служб рабочего стола нет. */
shell.trashItem = async (path) => {
  const trash = join(homedir(), '.local/share/Trash')
  await mkdir(join(trash, 'files'), { recursive: true, mode: 0o700 })
  await mkdir(join(trash, 'info'), { recursive: true, mode: 0o700 })
  const from = resolve(path)
  const end = extname(from)
  const stem = basename(from, end)
  const at = new Date(Date.now() - new Date().getTimezoneOffset() * 60_000).toISOString().slice(0, 19)
  const info = `[Trash Info]\nPath=${from.split('/').map(encodeURIComponent).join('/')}\nDeletionDate=${at}\n`
  for (let n = 1; ; n++) {
    const name = n === 1 ? `${stem}${end}` : `${stem} ${n}${end}`
    const note = join(trash, 'info', `${name}.trashinfo`)
    try {
      await writeFile(note, info, { flag: 'wx' })
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === 'EEXIST' && n < 1000) continue
      throw error
    }
    const to = join(trash, 'files', name)
    try {
      await rename(from, to).catch(async (error: NodeJS.ErrnoException) => {
        if (error.code !== 'EXDEV') throw error
        // Корзина подключена отдельно или файл на флешке: копия, затем удаление.
        await cp(from, to, { recursive: true, errorOnExist: true, force: false })
        await rm(from, { recursive: true })
      })
    } catch (error) {
      await rm(note, { force: true })
      throw error
    }
    return
  }
}
