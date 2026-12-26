/**
 * AgOS: между офисом и моделью. Со своей моделью работает agos-own.ts, подключённым ИИ
 * уходит обычная просьба офиса, но без функций, которым нужен интернет.
 */
import { OWN_MODEL, ownStep, type OwnStep } from './agos-own'
import type { AgentStreamCallbacks, AgentStreamHandle, AgentStreamRequest } from './types'

const NEEDS_NET = new Set([
  'web_search',
  'image_search',
  'search_images',
  'generate_image',
  'analyze_media',
  'insert_web_image',
  'run_cli',
  'run_genoffice',
])

interface Settings {
  provider?: string
  providers?: { custom?: { model?: string; profile?: object } }
}

type Send<S> = (request: AgentStreamRequest, cb: AgentStreamCallbacks, settings: S) => AgentStreamHandle

/** Схема ответа доезжает до службы полем запроса, которое офис и так умеет добавлять. */
function withSchema<S>(settings: S, schema: Record<string, unknown> | undefined): S {
  const s = settings as Settings
  const custom = s.providers?.custom
  if (!schema || !custom) return settings
  const bodyExtras = { response_format: { type: 'json_schema', json_schema: { name: 'reply', schema } } }
  return {
    ...s,
    providers: { ...s.providers, custom: { ...custom, profile: { ...custom.profile, bodyExtras } } },
  } as S
}

export function agosStream<S>(
  send: Send<S>,
  settings: S,
  request: AgentStreamRequest,
  cb: AgentStreamCallbacks,
): AgentStreamHandle {
  if ((settings as Settings).providers?.custom?.model !== OWN_MODEL)
    return send({ ...request, tools: request.tools.filter((t) => !NEEDS_NET.has(t.name)) }, cb, settings)

  let stopped = false
  let running: AgentStreamHandle | undefined
  const finish = (step: OwnStep) => {
    if (step.kind === 'say') cb.onDelta(step.text)
    else if (step.kind === 'call') {
      if (step.note) cb.onDelta(step.note)
      for (const c of step.calls) cb.onToolCall({ id: crypto.randomUUID(), name: c.name, input: c.input })
    }
    cb.onDone()
  }
  const take = (step: OwnStep) => {
    if (step.kind !== 'ask') return finish(step)
    let text = ''
    const { read } = step
    running = send(
      { ...request, system: step.system, messages: step.messages, tools: [] },
      read ? { ...cb, onDelta: (d) => (text += d), onDone: () => (stopped ? cb.onDone() : take(read(text))) } : cb,
      withSchema(settings, step.schema),
    )
  }
  // Не сразу: офис ждёт, что сначала получит, чем остановить ответ.
  queueMicrotask(() => {
    if (stopped) return cb.onDone()
    take(ownStep(request.system, request.messages, request.tools))
  })
  return {
    cancel: () => {
      stopped = true
      running?.cancel()
    },
  }
}
