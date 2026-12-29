/**
 * AgOS: шаблоны (.dotx, .xltx, .potx), показ (.ppsx) и файлы с макросами (.docm, .pptm)
 * это те же документы с другим типом главной части. Офис открывает их копией:
 * обычным документом без макросов.
 */
import JSZip from 'jszip'
import { assertZipInflatesWithinLimits } from './index'

const MAIN: [RegExp, string][] = [
  [
    /application\/vnd\.(openxmlformats-officedocument\.wordprocessingml|ms-word)\.\w+(\.macroEnabled(Template)?)?\.main\+xml/g,
    'application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml',
  ],
  [
    /application\/vnd\.(openxmlformats-officedocument\.spreadsheetml|ms-excel)\.(sheet|template)(\.macroEnabled)?\.main\+xml/g,
    'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml',
  ],
  [
    /application\/vnd\.(openxmlformats-officedocument\.presentationml|ms-powerpoint)\.(presentation|template|slideshow)(\.macroEnabled)?\.main\+xml/g,
    'application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml',
  ],
]
const MACROS = /vba(Project|Data)/i

export async function asPlainDocument(bytes: Uint8Array): Promise<Uint8Array> {
  await assertZipInflatesWithinLimits(bytes)
  const zip = await JSZip.loadAsync(bytes)
  const types = await zip.file('[Content_Types].xml')?.async('string')
  if (!types) throw new Error('not an Office document')
  zip.file(
    '[Content_Types].xml',
    MAIN.reduce((xml, [from, to]) => xml.replace(from, to), types).replace(
      /<(Override|Default)\b[^>]*>/g,
      (tag) => (tag.startsWith('<Override') && MACROS.test(tag) ? '' : tag),
    ),
  )
  for (const name of Object.keys(zip.files)) {
    if (MACROS.test(name)) zip.remove(name)
    else if (name.endsWith('.rels')) {
      const rels = (await zip.file(name)?.async('string')) ?? ''
      if (MACROS.test(rels)) {
        zip.file(
          name,
          rels.replace(/<Relationship\b[^>]*>/g, (tag) => (MACROS.test(tag) ? '' : tag)),
        )
      }
    }
  }
  return zip.generateAsync({ type: 'uint8array', compression: 'DEFLATE' })
}
