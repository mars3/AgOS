/* Ввод голосом в поля страниц (ADR 0026). Подгружается только в браузер, через LD_PRELOAD.
 *
 * В Firefox ESR 153 условие в accessible/atk/nsMaiInterfaceEditableText.cpp перевёрнуто
 * (`if (acc->IsTextRole()) return;`): InsertText отвечает «готово» и ничего не вписывает.
 * Поэтому текст получает метод ввода самого браузера, как с клавиатуры, в поле, где стоит курсор.
 * Поставить курсор заранее должен `shell/src/hands.rs`. */
#define _GNU_SOURCE
#include <dlfcn.h>

static void *field;

void gtk_im_context_focus_in(void *context) {
	void (*next)(void *) = (void (*)(void *))dlsym(RTLD_NEXT, "gtk_im_context_focus_in");
	field = context;
	next(context);
}

void gtk_im_context_focus_out(void *context) {
	void (*next)(void *) = (void (*)(void *))dlsym(RTLD_NEXT, "gtk_im_context_focus_out");
	if (field == context)
		field = 0;
	next(context);
}

void atk_editable_text_insert_text(void *text, const char *string, int length, int *position) {
	void (*emit)(void *, const char *, ...) = (void (*)(void *, const char *, ...))dlsym(RTLD_DEFAULT, "g_signal_emit_by_name");
	(void)text, (void)length, (void)position;
	if (field && emit)
		emit(field, "commit", string);
}
