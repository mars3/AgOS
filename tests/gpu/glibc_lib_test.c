/* Открывает glibc_lib.so из обычной программы musl и проверяет в двух потоках. */
#include <dlfcn.h>
#include <pthread.h>
#include <stdio.h>

static int (*check)(void);
static void *other(void *out) { *(int *)out = check(); return 0; }
static void *wait_first(void *out) {
	pthread_barrier_t *b = out;
	pthread_barrier_wait(b);
	pthread_barrier_wait(b);
	return (void *)(long)check();
}

int main(int argc, char **argv) {
	(void)argc;
	pthread_barrier_t b;
	pthread_t old, new;
	void *early;
	int late = -1;
	/* Один поток начат до dlopen, другой после. */
	pthread_barrier_init(&b, 0, 2);
	pthread_create(&old, 0, wait_first, &b);
	pthread_barrier_wait(&b);
	void *lib = dlopen(argv[1], RTLD_NOW);
	if (!lib) { fprintf(stderr, "%s\n", dlerror()); return 1; }
	check = (int (*)(void))dlsym(lib, "check");
	int here = check();
	pthread_barrier_wait(&b);
	pthread_join(old, &early);
	pthread_create(&new, 0, other, &late);
	pthread_join(new, 0);
	printf("здесь %d, прежний поток %ld, новый поток %d\n", here, (long)early, late);
	return here || early || late;
}
