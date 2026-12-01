/* Drives the linked library through its five functions: open a tree, build, query, a bad method, free. */
#include <stdio.h>
#include <string.h>
#include "kartta.h"

static void show(const char *what, KarttaString s) {
    printf("%s: %.*s\n", what, s.len > 160 ? 160 : (int)s.len, s.ptr ? (const char *)s.ptr : "(null)");
    kartta_string_free(s);
}

int main(int argc, char **argv) {
    char params[1024];
    size_t n = 0;
    n += (size_t)snprintf(params, sizeof params, "{\"root\":\"");
    for (const char *p = argv[1]; *p; p++) {
        if (*p == '\\') params[n++] = '\\';
        params[n++] = *p;
    }
    n += (size_t)snprintf(params + n, sizeof params - n, "\"}");

    printf("abi %u header %d\n", kartta_abi_version(), KARTTA_ABI_VERSION);
    KarttaString error = {0};
    KarttaHandle *handle = kartta_open((const uint8_t *)params, n, &error);
    if (!handle) {
        show("open failed", error);
        return 1;
    }
    show("build", kartta_call(handle, "build", NULL, 0));
    show("stats", kartta_call(handle, "stats", NULL, 0));
    static const char query[] = "{\"name\":\"main\"}";
    show("callers", kartta_call(handle, "callers", (const uint8_t *)query, sizeof query - 1));
    show("nope", kartta_call(handle, "nope", NULL, 0));
    kartta_free(handle);
    puts("freed");
    return 0;
}
