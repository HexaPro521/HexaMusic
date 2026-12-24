/* There is nowhere to print to. */
#pragma once
#include <stddef.h>
#include <stdarg.h>
typedef struct FILE FILE;
#define stderr ((FILE *)0)
#define stdout ((FILE *)0)
#define SEEK_SET 0
#define SEEK_CUR 1
#define SEEK_END 2
static inline int fprintf(FILE *f, const char *s, ...) { (void)f; (void)s; return 0; }
static inline int vfprintf(FILE *f, const char *s, va_list a) { (void)f; (void)s; (void)a; return 0; }
static inline int printf(const char *s, ...) { (void)s; return 0; }
static inline int sprintf(char *b, const char *s, ...) { (void)s; b[0] = 0; return 0; }
static inline int snprintf(char *b, size_t n, const char *s, ...) { (void)s; if (n) b[0] = 0; return 0; }
static inline int fflush(FILE *f) { (void)f; return 0; }
static inline int fseek(FILE *f, long o, int w) { (void)f; (void)o; (void)w; return -1; }
static inline long ftell(FILE *f) { (void)f; return -1; }
static inline size_t fread(void *p, size_t s, size_t n, FILE *f) { (void)p; (void)s; (void)n; (void)f; return 0; }
static inline size_t fwrite(const void *p, size_t s, size_t n, FILE *f) { (void)p; (void)s; (void)n; (void)f; return 0; }
