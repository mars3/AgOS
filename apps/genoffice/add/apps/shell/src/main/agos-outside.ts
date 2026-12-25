/**
 * AgOS: офис закрыт в песочнице, поэтому открыть «Агенты» или ссылку сам не может.
 * Он пишет просьбу в канал, а выполняет её запускающий сценарий снаружи (apps/genoffice/agos-office).
 */
import { closeSync, constants, openSync, writeSync } from 'node:fs'
import { shell } from 'electron'

function ask(line: string): void {
  const pipe = process.env.AGOS_OUTSIDE
  if (!pipe) return
  try {
    const fd = openSync(pipe, constants.O_WRONLY | constants.O_NONBLOCK)
    writeSync(fd, `${line}\n`)
    closeSync(fd)
  } catch (error) {
    console.warn('[agos] просьба не передана:', error)
  }
}

export const openAgents = (): void => ask('agents')

shell.openExternal = async (url) => {
  const { protocol, href } = new URL(url)
  // Длиннее 2000 букв в канал не уходит целиком.
  if (/^https?:$/.test(protocol) && href.length < 2000) ask(`url ${href}`)
}
