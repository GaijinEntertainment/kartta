#include <pthread.h>
#include <stdio.h>

int main(void) {
	pthread_attr_t attr;
	size_t size = 0;
	pthread_attr_init(&attr);
	pthread_attr_getstacksize(&attr, &size);
	printf("default thread stack: %zu\n", size);
	return 0;
}
