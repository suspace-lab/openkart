#ifndef OPENKART_RL_H
#define OPENKART_RL_H
#include <stddef.h>
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif

/* All calls including destruction on the creating thread. On failure functions
 * return zero. Error text is borrowed until the next failure on this thread. */
const char *okrl_v1_error(void);
/* Borrowed immutable JSON capabilities. Valid until library unload.
 * Optional create field "era" defaults to "auto" for all v5 callers. */
const char *okrl_v1_describe(void);
uint64_t okrl_v1_create(const char *config_json);
int32_t okrl_v1_drop(uint64_t handle);
enum okrl_operation {
    OKRL_RESET, OKRL_STEP, OKRL_RESET_AT, OKRL_SAVE, OKRL_RESTORE, OKRL_LAST
};
/* STEP takes a positive repeat and one byte per row. RESET_AT takes a row
 * index. Other operations ignore arg and input. SAVE and RESTORE require
 * a single row. See docs/integration/rl-env.md for JSON, key bits and column definitions.
 * Use non-overlapping buffers. len is a float count, rows * (policy ? 86 : 55).
 * Raw output is [rows,55]. Policy output concatenates next, final and tail. */
int32_t okrl_v1_call(uint64_t handle, uint32_t operation, uint32_t arg,
                     const uint8_t *input, size_t n, float *output, size_t len);

#ifdef __cplusplus
}
#endif
#endif
