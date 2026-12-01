/*
 * Runs the wire's methods on one pthread of a chosen stack size, the way a cgo thread calls the library.
 * Since ADR 4.76, kartta_call runs each method on a thread of 8 MiB of its own, so the chosen size bounds only the
 * caller's share, the about 2 KiB that ADR states; the method's own depth shows only on a checkout before that rule.
 *
 * usage: stackprobe <root> <stack-bytes, 0 for the libc default> <method> <params-json> [build-params-json]
 *     [file to append a newline to after the build]
 *
 * Builds on a thread of 8 MiB first, so the probe's stack holds only the one call it measures, then runs method on a
 * thread of the asked size and prints the head of the answer. A stack overflow ends the process with SIGSEGV.
 */
#define _GNU_SOURCE
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "kartta.h"

struct Call {
    KarttaHandle *handle;
    const char *method;
    const char *params;
};

static void *run(void *argument) {
    struct Call *call = argument;
    pthread_attr_t attr;
    size_t size = 0;
    void *address = NULL;
    pthread_getattr_np(pthread_self(), &attr);
    pthread_attr_getstack(&attr, &address, &size);
    fprintf(stderr, "thread stack: %zu bytes, method %s\n", size, call->method);
    KarttaString answer =
        kartta_call(call->handle, call->method, (const uint8_t *)call->params, strlen(call->params));
    printf("%.*s\n", (int)(answer.len < 240 ? answer.len : 240), (const char *)answer.ptr);
    kartta_string_free(answer);
    return NULL;
}

static void on_thread(struct Call *call, size_t stack) {
    pthread_attr_t attr;
    pthread_t thread;
    pthread_attr_init(&attr);
    if (stack != 0) {
        pthread_attr_setstacksize(&attr, stack);
    }
    if (pthread_create(&thread, &attr, run, call) != 0) {
        perror("pthread_create");
        exit(2);
    }
    pthread_join(thread, NULL);
}

int main(int argc, char **argv) {
    if (argc < 5) {
        fprintf(stderr, "usage: %s <root> <stack> <method> <params> [build-params]\n", argv[0]);
        return 2;
    }
    char open[4096];
    snprintf(open, sizeof open, "{\"root\":\"%s\"}", argv[1]);
    KarttaString error;
    KarttaHandle *handle = kartta_open((const uint8_t *)open, strlen(open), &error);
    if (handle == NULL) {
        printf("%.*s\n", (int)error.len, (const char *)error.ptr);
        return 1;
    }
    const char *build = argc > 5 ? argv[5] : "{\"stamps\":true}";
    struct Call built = {handle, "build", build};
    on_thread(&built, 8u << 20);
    /* A named file changes after the build, so the refresh reads it again on the calling thread. */
    if (argc > 6) {
        FILE *file = fopen(argv[6], "a");
        if (file == NULL) {
            perror("fopen");
            return 2;
        }
        fputs("\n", file);
        fclose(file);
    }
    struct Call call = {handle, argv[3], argv[4]};
    on_thread(&call, strtoul(argv[2], NULL, 10));
    kartta_free(handle);
    return 0;
}
