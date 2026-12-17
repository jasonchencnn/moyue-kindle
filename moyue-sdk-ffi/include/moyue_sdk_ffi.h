#ifndef MOYUE_SDK_FFI_H
#define MOYUE_SDK_FFI_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Pass NUL-terminated UTF-8 strings. All returned strings belong to the caller.
 * JSON envelope: {"ok":true,"data":...} or {"ok":false,"error":{...}}. */
char *sdk_open(const char *request);
char *sdk_call(uint64_t handle, const char *method, const char *request);
char *sdk_close(uint64_t handle);
void sdk_string_free(char *response);

#ifdef __cplusplus
}
#endif
#endif
