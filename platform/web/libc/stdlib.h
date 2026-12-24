/* The few C library declarations LAME needs. The functions are in src/libc_web.rs. */
#pragma once
#include <stddef.h>
void *malloc(size_t);
void *calloc(size_t, size_t);
void *realloc(void *, size_t);
void free(void *);
void qsort(void *, size_t, size_t, int (*)(const void *, const void *));
static inline int abs(int x) { return x < 0 ? -x : x; }
static inline long labs(long x) { return x < 0 ? -x : x; }
static inline void exit(int c) { (void)c; __builtin_trap(); }
static inline void abort(void) { __builtin_trap(); }
static inline int atoi(const char *s) { int v = 0; while (*s >= '0' && *s <= '9') v = v * 10 + *s++ - '0'; return v; }
#define alloca __builtin_alloca
static inline long strtol(const char *s, char **end, int base) { long v = 0; (void)base; while (*s >= '0' && *s <= '9') v = v * 10 + *s++ - '0'; if (end) *end = (char *)s; return v; }
