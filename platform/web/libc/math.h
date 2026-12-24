#pragma once
#define M_PI 3.14159265358979323846
#define M_LN10 2.30258509299404568402
#define M_LN2 0.69314718055994530942
#define M_SQRT2 1.41421356237309504880
#define HUGE_VAL __builtin_huge_val()
double sin(double); double cos(double); double tan(double); double atan(double); double atan2(double, double);
double exp(double); double exp2(double); double log(double); double log10(double); double pow(double, double);
float sinf(float); float cosf(float); float expf(float); float logf(float); float log10f(float); float powf(float, float);
static inline double sqrt(double x) { return __builtin_sqrt(x); }
static inline double fabs(double x) { return __builtin_fabs(x); }
static inline double floor(double x) { return __builtin_floor(x); }
static inline double ceil(double x) { return __builtin_ceil(x); }
static inline float sqrtf(float x) { return __builtin_sqrtf(x); }
static inline float fabsf(float x) { return __builtin_fabsf(x); }
static inline float floorf(float x) { return __builtin_floorf(x); }
