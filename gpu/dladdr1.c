/* dladdr1 из glibc: без неё не открываются libnvidia-glcore и libnvidia-eglcore.
 * Добавляется в gcompat, где её нет. */
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include <dlfcn.h>
#include <link.h>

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
