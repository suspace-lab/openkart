// A v1 caller. Keep the old declarations even when the provider changes.
#include <assert.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

const char *okrl_v1_error(void);
const char *okrl_v1_describe(void);
uint64_t okrl_v1_create(const char *);
int32_t okrl_v1_drop(uint64_t);
int32_t okrl_v1_call(uint64_t, uint32_t, uint32_t, const uint8_t *, size_t,
                     float *, size_t);

#include "openkart_rl.h"

_Static_assert(OKRL_RESET == 0 && OKRL_STEP == 1 && OKRL_RESET_AT == 2 &&
               OKRL_SAVE == 3 && OKRL_RESTORE == 4 && OKRL_LAST == 5,
               "v1 operation numbers changed");

int main(void) {
    const char *caps = okrl_v1_describe();
    assert(caps && strstr(caps, "rawWidths"));
    assert(okrl_v1_create("{}") == 0);
    assert(okrl_v1_error() && *okrl_v1_error());
    assert(!okrl_v1_call(0, OKRL_RESET, 0, NULL, 0, NULL, 0));
    assert(!okrl_v1_drop(0));
    return 0;
}
