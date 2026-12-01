#include <stdio.h>
#include <string.h>
#include "kartta.h"

/* Calls the scratch method `boom`, whose panic must come back as the code "internal", then asks version on the handle. */
int main(void) {
  KarttaString error = {0};
  const char *open = "{\"root\":\".\"}";
  KarttaHandle *handle = kartta_open((const uint8_t *)open, strlen(open), &error);
  if (handle == NULL) return 2;
  KarttaString answer = kartta_call(handle, "boom", NULL, 0);
  printf("%.*s\n", (int)answer.len, (const char *)answer.ptr);
  kartta_string_free(answer);
  answer = kartta_call(handle, "version", NULL, 0);
  printf("%.40s\n", (const char *)answer.ptr);
  kartta_string_free(answer);
  kartta_free(handle);
  return 0;
}
