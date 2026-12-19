/* Loads the products named on its command line into one process, as node
 * loads two addons, `RTLD_GLOBAL` so that a symbol either publishes could
 * bind the other's references, and asks each whether it keeps its literal's
 * hash in its own static-string hash table. */
#include <dlfcn.h>
#include <stdio.h>

int main(int argc, char **argv) {
  int failures = 0;
  for (int at = 1; at < argc; at++) {
    void *product = dlopen(argv[at], RTLD_NOW | RTLD_GLOBAL);
    if (product == NULL) {
      printf("FAIL %s did not load: %s\n", argv[at], dlerror());
      return 1;
    }
    int (*keeps)(void) =
        (int (*)(void))dlsym(product, "product_keeps_its_literal");
    const int holds = keeps != NULL && keeps();
    printf("%s product %d keeps its literal's hash\n", holds ? "ok" : "FAIL",
           at);
    failures += !holds;
  }
  return failures != 0;
}
