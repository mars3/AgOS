/**
 * AgOS: офис без сети и без ключей. Все ИИ, своя модель и подключённые в «Агентах»,
 * доступны через один сокет службы, и список моделей офис берёт оттуда же.
 */
import { request } from 'node:http'
import { Readable } from 'node:stream'
import { resolveCustomEndpoints } from './custom-endpoints'
import { AGOS_BASE, setAgosFetch } from './fetch'
import type { AiCustomModelProfile, AiSettings } from './types'

const SOCKET = process.env.AGOS_AI_SOCKET ?? '/run/agos/openai.sock'
const LIST_TIMEOUT = 3000

/** Отказ службы уже написан для человека, поэтому показываем его как есть. */
async function agosFetch(url: string, init: RequestInit = {}): Promise<Response> {
  const response = await new Promise<Response>((resolve, reject) => {
    const req = request(
      {
        socketPath: SOCKET,
        path: new URL(url).pathname,
        method: init.method ?? 'GET',
        headers: { 'Content-Type': 'application/json' },
        ...(init.signal ? { signal: init.signal } : {}),
      },
      (res) => {
        const body = Readable.toWeb(res) as unknown as ReadableStream<Uint8Array>
        const type = res.headers['content-type'] ?? 'application/json'
        resolve(new Response(body, { status: res.statusCode ?? 502, headers: { 'content-type': type } }))
      },
    )
    req.on('error', (e) =>
      reject(
        init.signal?.aborted
          ? e
          : new Error('Помощник ещё не готов. Подождите минуту и попросите ещё раз.'),
      ),
    )
    req.end(typeof init.body === 'string' ? init.body : undefined)
  })
  if (response.ok) return response
  const refused = (await response.json().catch(() => null)) as {
    error?: { message?: string }
  } | null
  throw new Error(refused?.error?.message ?? 'ИИ не ответил. Попробуйте ещё раз.')
}
setAgosFetch(agosFetch)

async function models(): Promise<AiCustomModelProfile[]> {
  const response = await agosFetch(`${AGOS_BASE}/models`, {
    signal: AbortSignal.timeout(LIST_TIMEOUT),
  })
  const { data } = (await response.json()) as {
    data: {
      id: string
      display_name: string
      supports_images?: boolean
      max_output_tokens?: number
    }[]
  }
  return data.map((m) => ({
    id: m.id,
    name: m.display_name,
    ...(m.supports_images === undefined ? {} : { vision: m.supports_images }),
    ...(m.max_output_tokens ? { maxTokens: m.max_output_tokens } : {}),
  }))
}

/** Настройки ИИ: из сохранённых берётся только выбор человека, остальное знает служба. */
export async function agosSettings(stored: Partial<AiSettings>): Promise<AiSettings> {
  // Служба ещё поднимается: своя модель есть всегда, а выбор человека не теряем.
  const picked = stored.providers?.custom?.model
  const own = { id: 'own', name: 'Своя модель, без интернета', vision: false }
  const list = await models().catch(() => stored.customEndpoints?.[0]?.modelProfiles ?? [own])
  const model = (list.find((m) => m.id === picked) ?? list.find((m) => m.id === 'own') ?? own).id
  return resolveCustomEndpoints({
    provider: 'custom',
    providers: {} as AiSettings['providers'],
    gskToolsEnabled: false,
    customEndpoint: 'agos',
    customEndpoints: [
      {
        id: 'agos',
        name: 'AgOS',
        baseUrl: AGOS_BASE,
        apiKey: 'agos',
        model,
        models: list.map((m) => m.id),
        modelProfiles: list,
      },
    ],
  })
}
