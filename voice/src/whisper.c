// Тонкая прослойка к whisper.cpp. Она собирается с whisper.h той версии, которая
// стоит в системе, поэтому раскладка структур не может разойтись с библиотекой.
//
// Настройки распознавания взяты из anarlog, crates/whisper-local/src/model/actual.rs,
// коммит c07224906b4070bdb66a595e962ebca0e578793e.
// Copyright (c) 2023-present Fastrepl, Inc. MIT, текст в LICENSES/anarlog-MIT.txt.
// Изменено: язык выбирается по короткому списку кодов, добавлено окно звука,
// прошлая фраза не подсказывает следующую.

#include <ggml-backend.h>
#include <stdlib.h>
#include <string.h>
#include <whisper.h>

static void quiet(enum ggml_log_level level, const char *text, void *data) {
    (void)level;
    (void)text;
    (void)data;
}

struct whisper_context *agos_whisper_open(const char *path) {
    whisper_log_set(quiet, NULL);
    ggml_backend_load_all();
    struct whisper_context_params p = whisper_context_default_params();
    p.use_gpu = false;
    return whisper_init_from_file_with_params(path, p);
}

void agos_whisper_close(struct whisper_context *ctx) { whisper_free(ctx); }

// Самый вероятный язык из списка. NULL, если определить не удалось.
static const char *pick_language(struct whisper_context *ctx, const float *pcm, int n, int threads,
                                 const char *const *langs, int n_langs) {
    if (n_langs == 1) return langs[0];
    if (whisper_pcm_to_mel(ctx, pcm, n, threads) != 0) return NULL;
    float *probs = calloc((size_t)whisper_lang_max_id() + 1, sizeof(float));
    if (!probs) return NULL;
    const char *best = NULL;
    if (whisper_lang_auto_detect(ctx, 0, threads, probs) >= 0) {
        float top = -1.0f;
        for (int i = 0; i < n_langs; i++) {
            int id = whisper_lang_id(langs[i]);
            if (id >= 0 && probs[id] > top) {
                top = probs[id];
                best = langs[i];
            }
        }
    }
    free(probs);
    return best;
}

// Возвращает текст, который освобождает agos_whisper_free_text, или NULL при ошибке.
char *agos_whisper_run(struct whisper_context *ctx, const float *pcm, int n, int threads, int audio_ctx,
                       const char *const *langs, int n_langs, float *no_speech) {
    const char *lang = pick_language(ctx, pcm, n, threads, langs, n_langs);
    if (!lang) return NULL;

    struct whisper_full_params p = whisper_full_default_params(WHISPER_SAMPLING_GREEDY);
    p.greedy.best_of = 1;
    p.n_threads = threads;
    p.audio_ctx = audio_ctx;
    p.language = lang;
    p.translate = false;
    p.detect_language = false;
    p.no_context = true;
    p.no_timestamps = true;
    p.token_timestamps = false;
    p.split_on_word = true;
    p.single_segment = true;
    p.temperature = 0.0f;
    p.temperature_inc = 0.2f;
    p.suppress_blank = true;
    p.suppress_nst = true;
    p.print_special = false;
    p.print_progress = false;
    p.print_realtime = false;
    p.print_timestamps = false;
    if (whisper_full(ctx, p, pcm, n) != 0) return NULL;

    int segments = whisper_full_n_segments(ctx);
    size_t len = 0;
    *no_speech = 0.0f;
    for (int i = 0; i < segments; i++) {
        len += strlen(whisper_full_get_segment_text(ctx, i));
        float s = whisper_full_get_segment_no_speech_prob(ctx, i);
        if (s > *no_speech) *no_speech = s;
    }
    char *text = calloc(len + 1, 1);
    if (!text) return NULL;
    for (int i = 0; i < segments; i++) strcat(text, whisper_full_get_segment_text(ctx, i));
    return text;
}

void agos_whisper_free_text(char *text) { free(text); }
