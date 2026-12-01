#include <stdio.h>
#include <string.h>
#include "kartta.h"

/* Opens a tree, asks version, and prints the answer. With CLASH set it defines a tree-sitter name of its own. */
#ifdef CLASH
void ts_parser_new(void) {}
#endif

int main(void) {
  if (kartta_abi_version() != KARTTA_ABI_VERSION) return 1;
  KarttaString error = {0};
  const char *open = "{\"root\":\".\"}";
  KarttaHandle *handle = kartta_open((const uint8_t *)open, strlen(open), &error);
  if (handle == NULL) return 2;
  KarttaString answer = kartta_call(handle, "version", NULL, 0);
  printf("%.*s\n", (int)answer.len, (const char *)answer.ptr);
  kartta_string_free(answer);
  kartta_free(handle);
  return 0;
}
