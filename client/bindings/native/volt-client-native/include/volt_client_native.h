#ifndef VOLT_CLIENT_NATIVE_H
#define VOLT_CLIENT_NATIVE_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct VoltNativeRuntime VoltNativeRuntime;

uint32_t volt_native_abi_version(void);

VoltNativeRuntime *volt_native_runtime_new(const char *endpoint);
void volt_native_runtime_free(VoltNativeRuntime *runtime);

char *volt_native_call(
    VoltNativeRuntime *runtime,
    const char *method,
    const char *payload_json);
void volt_native_string_free(char *value);

#ifdef __cplusplus
}
#endif

#endif
