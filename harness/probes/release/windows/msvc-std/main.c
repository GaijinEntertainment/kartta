#include <stdio.h>

int probe_call(int n);

int main(void) {
    printf("probe(1)=%d probe(-1)=%d\n", probe_call(1), probe_call(-1));
    return 0;
}
