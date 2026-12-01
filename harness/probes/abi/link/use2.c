#include "kartta.h"
#include <stdio.h>
unsigned other_answer(void);
int main(void) { printf("%u %u\n", kartta_abi_version(), other_answer()); KarttaHandle *h = kartta_open(0, 0, 0); kartta_free(h); return 0; }
