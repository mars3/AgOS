/* Открывает библиотеки из списка по одной и называет те, что не открылись. */
#include <dlfcn.h>
#include <stdio.h>
#include <sys/wait.h>
#include <unistd.h>

int main(int argc, char **argv) {
	int bad = 0;
	for (int i = 1; i < argc; i++) {
		/* Каждую в своём процессе: соседка могла бы принести недостающее. */
		if (!fork()) {
			void *lib = dlopen(argv[i], RTLD_NOW);
			printf("%s: %s\n", argv[i], lib ? "ок" : dlerror());
			fflush(stdout);
			_exit(!lib);
		}
		int status;
		wait(&status);
		if (WIFSIGNALED(status)) printf("%s: упала, сигнал %d\n", argv[i], WTERMSIG(status));
		bad |= status != 0;
	}
	return bad;
}
