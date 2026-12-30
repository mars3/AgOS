/* То, чего из glibc не хватает драйверу NVIDIA в gcompat. */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include <dlfcn.h>
#include <link.h>
#include <pthread.h>

/* По этому имени libstdc++ внутри драйвера узнаёт, есть ли потоки. Нет имени:
 * std::call_once бросает исключение, и программа падает. */
int __pthread_key_create(pthread_key_t *key, void (*destroy)(void *))
{
	return pthread_key_create(key, destroy);
}

/* Без неё не открываются libnvidia-glcore и libnvidia-eglcore. */
int dladdr1(const void *addr, Dl_info *info, void **extra, int flags)
{
	void *lib;

	if (!dladdr(addr, info)) return 0;
	if (!flags) return 1;
	/* Нужна карта загрузки (RTLD_DL_LINKMAP). Запись о символе musl не отдаёт. */
	if (flags != 2) return 0;
	lib = dlopen(info->dli_fname, RTLD_LAZY | RTLD_NOLOAD);
	if (!lib) lib = dlopen(0, RTLD_LAZY);
	return lib && !dlinfo(lib, RTLD_DI_LINKMAP, extra);
}
