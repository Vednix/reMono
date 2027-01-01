#ifndef UNIVERSAL_TOAST_H
#define UNIVERSAL_TOAST_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define UNIVERSAL_TOAST_ABI_V1 1u

#define UNIVERSAL_TOAST_SLOT_TOP_QUICK   0u
#define UNIVERSAL_TOAST_SLOT_BOTTOM_WIDE 1u

#define UNIVERSAL_TOAST_TONE_INFO   0u
#define UNIVERSAL_TOAST_TONE_OK     1u
#define UNIVERSAL_TOAST_TONE_WARN   2u
#define UNIVERSAL_TOAST_TONE_ALERT  3u
#define UNIVERSAL_TOAST_TONE_MUTED  4u

#define UNIVERSAL_TOAST_FLAG_REPLACE_BY_TAG (1u << 0)
#define UNIVERSAL_TOAST_FLAG_CLEAR_TAG      (1u << 1)

typedef struct UniversalToastV1 {
    uint32_t abi_version;
    uint32_t size;
    uint8_t  slot;
    uint8_t  tone;
    uint16_t flags;
    uint32_t duration_ms; /* 0 = pinned/sticky for SLOT_BOTTOM_WIDE until CLEAR_TAG */
    uint64_t tag_id;
    const char* keycap_ptr;
    size_t      keycap_len;
    const char* label_ptr;
    size_t      label_len;
    const char* status_ptr;
    size_t      status_len;
} UniversalToastV1;

typedef int32_t (*universal_toast_v1_fn)(const UniversalToastV1* req);

#ifdef __cplusplus
}
#endif

#endif /* UNIVERSAL_TOAST_H */
