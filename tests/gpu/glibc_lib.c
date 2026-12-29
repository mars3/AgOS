/* Библиотека, собранная для glibc, с тем же, чем драйвер NVIDIA отличается от
 * обычных: ifunc, начальный TLS и рекурсивный мьютекс без инициализации. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <link.h>
#include <pthread.h>

static pthread_mutex_t lock = PTHREAD_RECURSIVE_MUTEX_INITIALIZER_NP;
__thread long slot __attribute__((tls_model("initial-exec"))) = 41;

static int chosen(void) { return 7; }
static int (*pick(void))(void) { return chosen; }
int via_ifunc(void) __attribute__((ifunc("pick")));

int check(void) {
	if (pthread_mutex_trylock(&lock) || pthread_mutex_trylock(&lock)) return 1;
	if (pthread_mutex_unlock(&lock) || pthread_mutex_unlock(&lock)) return 2;
	if (++slot != 42) return 3;
	if (via_ifunc() != 7) return 4;
	Dl_info info;
	struct link_map *map;
	if (!dladdr1((void *)check, &info, (void **)&map, RTLD_DL_LINKMAP)) return 5;
	return (void *)map->l_addr == info.dli_fbase ? 0 : 6;
}
