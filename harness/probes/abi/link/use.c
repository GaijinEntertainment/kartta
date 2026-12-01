#include "kartta.h"
#include <stdio.h>
int main(void) { printf("%u\n", kartta_abi_version()); KarttaHandle *h = kartta_open(0, 0, 0); kartta_free(h); return 0; }
