// Stable by-value C ABI for the optional stateless Rust grip implementation.
#pragma once
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct F1ceGripAxle {
    float front;
    float rear;
} F1ceGripAxle;

// compound: 0 = baseline, 1 = soft, 2 = hard; other values use baseline.
F1ceGripAxle f1ce_grip_modern(float kmh);
F1ceGripAxle f1ce_grip_w11(float kmh);
float f1ce_grip_compound(uint32_t compound, float wear);
float f1ce_grip_thermal(uint32_t compound, float temp);

#ifdef __cplusplus
}
#endif
