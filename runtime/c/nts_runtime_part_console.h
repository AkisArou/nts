/* Console. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#include <windows.h>

/* Windows opens stdout and stderr in text mode, which writes each `\n` as
 * `\r\n`; node writes `\n` on every platform, so a line must be the same
 * bytes on Windows as on Linux. Binary mode before `main`, for every program.
 * A program with no console -- a GUI one nothing redirected -- has no
 * descriptor to set (`_fileno` answers a negative one, and `_setmode` of it
 * ends the process through the CRT's invalid-parameter handler). */
__attribute__((constructor)) static void nts_stdio_binary(void) {
  int descriptors[] = {_fileno(stdout), _fileno(stderr)};
  for (size_t at = 0; at < sizeof descriptors / sizeof *descriptors; at++) {
    if (descriptors[at] >= 0) {
      _setmode(descriptors[at], _O_BINARY);
    }
  }
}
#endif

/* The node facade reports libuv's negative error numbers. On POSIX these
 * are -errno; Windows gives them a stable numbering independent of the CRT.
 * Numbers: libuv 1.52.1 include/uv/errno.h, bundled by node 24.20.0
 * (third_party/node/deps/uv/include/uv/errno.h).
 * Keep this cold translation here so every standard-stream caller uses the
 * same FILE, encoder and flush rather than linking a second writer. */
static double nts_stdio_error(int error) {
  if (error == 0)
    error = EIO;
#ifdef _WIN32
  switch (error) {
  case EACCES:
    return -4092;
  case EAGAIN:
    return -4088;
  case EBADF:
    return -4083;
  case EFAULT:
    return -4074;
  case EFBIG:
    return -4036;
  case EINTR:
    return -4072;
  case EINVAL:
    return -4071;
  case EIO:
    return -4070;
  case ENOMEM:
    return -4057;
  case ENOSPC:
    return -4055;
  case ENXIO:
    return -4033;
  case EPIPE:
    return -4047;
  default:
    return -4094; /* UV_UNKNOWN */
  }
#else
  return -(double)(error != 0 ? error : EIO);
#endif
}

static double nts_stdio_bytes(FILE *stream, const void *bytes, size_t length) {
  const unsigned char *at = bytes;
  while (length != 0) {
    errno = 0;
    size_t written = fwrite(at, 1, length, stream);
    at += written;
    length -= written;
    if (length != 0) {
      if (errno == EINTR) {
        clearerr(stream);
        continue;
      }
      return nts_stdio_error(errno);
    }
  }
  return 0;
}

static double nts_stdio_write(const NtsString *line, bool to_stderr,
                              bool newline) {
  FILE *stream = to_stderr ? stderr : stdout;
  /* Every call flushes its own stream before returning. */
  double result;
  /* ASCII as it is stored, U+0000 included: the common line costs a scan and
   * one write. Anything else is transcoded, on the stack when it is short. */
  if ((line->flags & NTS_TWO_BYTE) == 0) {
    const unsigned char *bytes = NTS_ELEMENTS(line, unsigned char);
    unsigned char high = 0;
    for (uint32_t at = 0; at < line->length; at++) {
      high |= bytes[at];
    }
    if ((high & 0x80u) == 0) {
      result = nts_stdio_bytes(stream, bytes, line->length);
      goto finish;
    }
  }
  if ((size_t)line->length > SIZE_MAX / 3u) {
    if (!newline)
      return nts_stdio_error(ENOMEM);
    fprintf(stderr, "nts: out of memory\n");
    abort();
  }
  char small[1024];
  size_t most = (size_t)line->length * 3u;
  char *out = most <= sizeof small ? small : (char *)nts_side_heap_alloc(most);
  if (!out) {
    if (!newline)
      return nts_stdio_error(ENOMEM);
    fprintf(stderr, "nts: out of memory\n");
    abort();
  }
  result = nts_stdio_bytes(stream, out, nts_write_utf8(line, out, false));
  if (out != small) {
    nts_heap_free(out);
  }
finish:
  if (result == 0 && newline && fputc('\n', stream) == EOF) {
    result = nts_stdio_error(errno);
  }
  if (fflush(stream) != 0 && result == 0) {
    result = nts_stdio_error(errno);
  }
  return result;
}

void nts_console_write(const NtsString *line, bool to_stderr) {
  NTS_NOT_REFUSED(line);
  (void)nts_stdio_write(line, to_stderr, true);
}

double nts_write_stdout(const NtsString *text) {
  NTS_NOT_REFUSED(text);
  return nts_stdio_write(text, false, false);
}

double nts_write_stderr(const NtsString *text) {
  NTS_NOT_REFUSED(text);
  return nts_stdio_write(text, true, false);
}

static bool nts_stdio_is_tty(int descriptor) {
#ifdef _WIN32
  /* A character device can be NUL rather than a console. Match the native
   * descriptor check, rather than treating every CRT character device as a
   * terminal. */
  HANDLE handle = (HANDLE)_get_osfhandle(descriptor);
  DWORD mode;
  return handle != INVALID_HANDLE_VALUE &&
         GetFileType(handle) == FILE_TYPE_CHAR && GetConsoleMode(handle, &mode);
#else
  return isatty(descriptor) != 0;
#endif
}

bool nts_stdout_is_tty(void) { return nts_stdio_is_tty(1); }

bool nts_stderr_is_tty(void) { return nts_stdio_is_tty(2); }
